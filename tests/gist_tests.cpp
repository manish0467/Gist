#include <QSqlDatabase>
#include <QSqlError>
#include <QSqlQuery>
#include <QTemporaryDir>
#include <QtTest>

#include "backend.h"
#include "theme.h"
#include "translator.h"

// UI-level tests against a real core engine on a temporary database. Nothing
// here touches the network or the real keyring.
class GistTests : public QObject {
    Q_OBJECT

    QTemporaryDir *m_dir = nullptr;

    // Creates the schema, then fills it with one account and a few messages.
    void seed() {
        { Backend schema(m_dir->path()); }
        auto db = QSqlDatabase::addDatabase("QSQLITE", "seed");
        db.setDatabaseName(m_dir->path() + "/gist.db");
        QVERIFY(db.open());
        QSqlQuery q(db);
        QVERIFY(q.exec("INSERT INTO accounts (id, name, email, imap_host, imap_port, smtp_host, smtp_port, username, auth, color) "
                       "VALUES ('a', 'Ada', 'ada@example.com', '127.0.0.1', 1, '127.0.0.1', 1, 'ada', 'password', '#64D2FF')"));
        auto add = [&](const QString &id, const QString &folder, int uid, const QString &from, const QString &to,
                       const QString &subject, qint64 ts, bool unread) {
            q.prepare("INSERT INTO messages (id, account_id, remote_uid, message_id, refs, sender_name, sender_email, "
                      "to_addrs, cc_addrs, subject, snippet, body, date, date_ts, folder, is_unread, is_starred) "
                      "VALUES (?, 'a', ?, ?, '<root@x>', ?, ?, ?, 'Carol <carol@example.com>, ada@example.com', ?, ?, ?, ?, ?, ?, ?, 0)");
            q.addBindValue(id);
            q.addBindValue(uid);
            q.addBindValue("<" + id + "@x>");
            q.addBindValue(from.section('<', 0, 0).trimmed());
            q.addBindValue(from.section('<', 1).remove('>'));
            q.addBindValue(to);
            q.addBindValue(subject);
            q.addBindValue("snippet " + subject);
            q.addBindValue("Line one\nLine two of " + subject);
            q.addBindValue(QDateTime::fromSecsSinceEpoch(ts, QTimeZone::UTC).toString(Qt::ISODate));
            q.addBindValue(ts);
            q.addBindValue(folder);
            q.addBindValue(unread ? 1 : 0);
            QVERIFY2(q.exec(), qPrintable(q.lastError().text()));
        };
        add("m1", "inbox", 1, "Bob <bob@example.com>", "Ada <ada@example.com>", "Old news", 1000, false);
        add("m2", "inbox", 2, "Bob <bob@example.com>", "Ada <ada@example.com>", "Lunch plans", 3000, true);
        add("m3", "inbox", 3, "Eve <eve@example.com>", "Ada <ada@example.com>", "Re: Invoice", 2000, true);
        add("m4", "archive", 4, "Zed <zed@example.com>", "Ada <ada@example.com>", "Archived thing", 500, false);
        // An HTML message with a tracking pixel and a PDF attachment.
        q.prepare("INSERT INTO messages (id, account_id, remote_uid, message_id, sender_name, sender_email, to_addrs, "
                  "subject, snippet, body, body_html, has_attachments, date, date_ts, folder, is_unread, is_starred) "
                  "VALUES ('rich', 'a', 9, '<rich@x>', 'Shop', 'news@shop.example', 'ada@example.com', 'Receipt', "
                  "'Thanks', 'Thanks for your order.', ?, 1, '1970-01-01T00:16:40Z', 1000, 'archive', 0, 0)");
        q.addBindValue(QString("<p onclick=\"x()\">Thanks for <b>your order</b></p><script>alert(1)</script>"
                               "<img src=\"https://track.example/p.gif\"><a href=\"https://shop.example\">View</a>"));
        QVERIFY2(q.exec(), qPrintable(q.lastError().text()));
        QVERIFY(q.exec("INSERT INTO attachments (message_id, idx, filename, mime, size, content_id, inline) "
                       "VALUES ('rich', 0, 'receipt.pdf', 'application/pdf', 2048, '', 0), "
                       "('rich', 1, 'logo.png', 'image/png', 10, 'logo@x', 1)"));
        db.close();
        db = QSqlDatabase();
        QSqlDatabase::removeDatabase("seed");
    }

    int pendingOps() {
        int n = -1;
        {
            auto db = QSqlDatabase::addDatabase("QSQLITE", "probe");
            db.setDatabaseName(m_dir->path() + "/gist.db");
            if (db.open()) {
                QSqlQuery q("SELECT COUNT(*) FROM pending_ops", db);
                if (q.next())
                    n = q.value(0).toInt();

            }
        }
        QSqlDatabase::removeDatabase("probe");
        return n;
    }

private slots:
    void initTestCase() {
        qputenv("GIST_SECRET_BACKEND", "memory");
    }

    void init() {
        m_dir = new QTemporaryDir;
        QVERIFY(m_dir->isValid());
    }

    void cleanup() {
        delete m_dir;
        m_dir = nullptr;
    }

    void testFreshStartHasNoFakeData() {
        Backend backend(m_dir->path());
        QVERIFY(backend.threads().isEmpty());
        QVERIFY(!backend.hasAccounts());
        QCOMPARE(backend.unreadCount(), 0);
        QCOMPARE(backend.activeFolder(), QString("inbox"));
        QVERIFY(backend.currentThread().isEmpty());
        // Actions on an empty view are harmless.
        backend.archiveCurrent();
        backend.nextThread();
        backend.primaryAction();
    }

    void testThreadsNewestFirstAndCounts() {
        seed();
        Backend backend(m_dir->path());
        QVERIFY(backend.hasAccounts());
        const auto t = backend.threads();
        QCOMPARE(t.size(), 3);
        QCOMPARE(t[0].toMap().value("id").toString(), QString("m2"));
        QCOMPARE(t[1].toMap().value("id").toString(), QString("m3"));
        QCOMPARE(t[0].toMap().value("accountColor").toString(), QString("#64D2FF"));
        QCOMPARE(backend.unreadCount(), 2);
        QCOMPARE(backend.selectedThreadIndex(), 0);
    }

    void testOpeningMarksReadAndPersists() {
        seed();
        {
            Backend backend(m_dir->path());
            backend.selectThread(1); // m3, unread
            QCOMPARE(backend.currentThread().value("id").toString(), QString("m3"));
            QCOMPARE(backend.currentThread().value("isUnread").toBool(), false);
            QCOMPARE(backend.unreadCount(), 1);
        }
        QCOMPARE(pendingOps(), 1); // \Seen queued for the server
        Backend reopened(m_dir->path());
        QCOMPARE(reopened.unreadCount(), 1);
    }

    void testArchiveStarAndFolders() {
        seed();
        Backend backend(m_dir->path());
        backend.selectThread(0);
        backend.toggleStarCurrent();
        QCOMPARE(backend.starredCount(), 1);
        QVERIFY(backend.currentThread().value("isStarred").toBool());

        backend.archiveCurrent();
        QCOMPARE(backend.threads().size(), 2);
        QCOMPARE(backend.selectedThreadIndex(), 0); // stays in place for j/k flow
        QCOMPARE(backend.currentThread().value("id").toString(), QString("m3"));

        backend.selectFolder("archive");
        QCOMPARE(backend.threads().size(), 3);
        backend.selectFolder("starred");
        QCOMPARE(backend.threads().size(), 1);

        backend.selectFolder("archive");
        backend.selectThread(0);
        backend.moveCurrentToInbox();
        backend.selectFolder("inbox");
        QCOMPARE(backend.threads().size(), 3);
    }

    void testDeleteGoesToTrashThenForever() {
        seed();
        Backend backend(m_dir->path());
        backend.deleteCurrent();
        backend.selectFolder("trash");
        QCOMPARE(backend.threads().size(), 1);
        backend.deleteCurrent();
        QVERIFY(backend.threads().isEmpty());
    }

    void execSql(const QString &sql) {
        {
            auto db = QSqlDatabase::addDatabase("QSQLITE", "exec");
            db.setDatabaseName(m_dir->path() + "/gist.db");
            QVERIFY(db.open());
            QSqlQuery q(db);
            QVERIFY2(q.exec(sql), qPrintable(q.lastError().text()));
        }
        QSqlDatabase::removeDatabase("exec");
    }

    void testInboxSplitsPeopleFromLists() {
        seed();
        execSql("UPDATE messages SET bulk = 1, list_unsubscribe = '<mailto:leave@example.com>' WHERE id = 'm3'");
        Backend backend(m_dir->path());
        QVERIFY(backend.splitInbox());
        QVERIFY(backend.categoryShown());
        QCOMPARE(backend.category(), QString("important"));
        QCOMPARE(backend.threads().size(), 2);
        QCOMPARE(backend.threads()[0].toMap().value("initials").toString(), QString("B"));
        QCOMPARE(backend.importantUnread(), 1);
        QCOMPARE(backend.otherUnread(), 1);
        QCOMPARE(backend.unreadCount(), 2);

        backend.setCategory("other");
        QCOMPARE(backend.threads().size(), 1);
        QCOMPARE(backend.currentThread().value("id").toString(), QString("m3"));
        QCOMPARE(backend.currentThread().value("listUnsubscribe").toString(), QString("<mailto:leave@example.com>"));

        // A search looks through both sides.
        backend.setSearchQuery("lunch");
        QVERIFY(!backend.categoryShown());
        QCOMPARE(backend.threads().size(), 1);
        backend.setSearchQuery("");

        // One account at a time.
        backend.selectAccount("nobody");
        QVERIFY(backend.threads().isEmpty());
        backend.selectAccountAt(-1);
        QCOMPARE(backend.activeAccount(), QString());
    }

    void testUndoBringsAnArchivedConversationBack() {
        seed();
        Backend backend(m_dir->path());
        backend.selectThread(0);
        const QString id = backend.currentThread().value("id").toString();
        // (The held server change is checked in the core's tests: a second
        // SQLite library in this process cannot read the core's open database.)
        backend.archiveCurrent();
        QCOMPARE(backend.threads().size(), 2);
        QCOMPARE(backend.undoLabel(), QString("Moved to Archive"));
        backend.undo();
        QVERIFY(backend.undoLabel().isEmpty());
        QCOMPARE(backend.threads().size(), 3);
        QCOMPARE(backend.currentThread().value("id").toString(), id);
        backend.selectFolder("archive");
        QCOMPARE(backend.threads().size(), 2); // only what was there before
        backend.undo(); // nothing left: harmless
    }

    void testSnoozeHidesAndReturns() {
        seed();
        Backend backend(m_dir->path());
        backend.selectThread(0);
        backend.snoozeCurrent(QDateTime::currentSecsSinceEpoch() + 3600);
        QCOMPARE(backend.threads().size(), 2);
        QCOMPARE(backend.snoozedCount(), 1);
        QVERIFY(backend.undoLabel().startsWith("Snoozed until"));
        backend.selectFolder("snoozed");
        QCOMPARE(backend.threads().size(), 1);
        QVERIFY(!backend.threads()[0].toMap().value("snoozedLabel").toString().isEmpty());
        backend.unsnoozeCurrent();
        QVERIFY(backend.threads().isEmpty());
        backend.selectFolder("inbox");
        QCOMPARE(backend.threads().size(), 3);
    }

    void testSnoozePresets() {
        // Tuesday 10:00: the working day is still ahead.
        const QDateTime tue(QDate(2026, 12, 8), QTime(10, 0));
        QStringList labels;
        for (const auto &v : Backend::snoozePresets(tue))
            labels << v.toMap().value("label").toString();
        QCOMPARE(labels, QStringList({"Later today", "This evening", "Tomorrow", "This weekend", "Next week"}));
        const auto first = Backend::snoozePresets(tue).first().toMap();
        QCOMPARE(QDateTime::fromSecsSinceEpoch(first.value("until").toLongLong()), QDateTime(tue.date(), QTime(13, 0)));
        const auto last = Backend::snoozePresets(tue).last().toMap();
        QCOMPARE(QDateTime::fromSecsSinceEpoch(last.value("until").toLongLong()), QDateTime(QDate(2026, 12, 14), QTime(8, 0)));
        // Saturday night: no evening, no weekend.
        labels.clear();
        for (const auto &v : Backend::snoozePresets(QDateTime(QDate(2026, 12, 12), QTime(22, 30))))
            labels << v.toMap().value("label").toString();
        QCOMPARE(labels, QStringList({"Tomorrow", "Next week"}));
        // Small hours: this morning.
        QCOMPARE(Backend::snoozePresets(QDateTime(tue.date(), QTime(2, 0))).first().toMap().value("label").toString(),
                 QString("This morning"));
    }

    void testUnsubscribeLinkPrefersTheWeb() {
        QCOMPARE(Backend::unsubscribeLink("<mailto:leave@x.example?subject=stop>, <https://x.example/u?id=1>"),
                 QString("https://x.example/u?id=1"));
        QCOMPARE(Backend::unsubscribeLink("<mailto:leave@x.example>"), QString("mailto:leave@x.example"));
        QVERIFY(Backend::unsubscribeLink("").isEmpty());
        QVERIFY(Backend::unsubscribeLink("<ftp://x.example>").isEmpty());
    }

    void testSearch() {
        seed();
        Backend backend(m_dir->path());
        backend.setSearchQuery("invoice");
        QCOMPARE(backend.threads().size(), 1);
        QCOMPARE(backend.currentThread().value("id").toString(), QString("m3"));
        backend.setSearchQuery("");
        QCOMPARE(backend.threads().size(), 3);
    }

    void testReplyContext() {
        seed();
        Backend backend(m_dir->path());
        backend.selectThread(0); // m2 from Bob
        const auto r = backend.replyContext(false);
        QCOMPARE(r.value("to").toString(), QString("Bob <bob@example.com>"));
        QCOMPARE(r.value("subject").toString(), QString("Re: Lunch plans"));
        QCOMPARE(r.value("inReplyTo").toString(), QString("<m2@x>"));
        QCOMPARE(r.value("references").toString(), QString("<root@x> <m2@x>"));
        QVERIFY(r.value("quote").toString().contains("> Line two of Lunch plans"));
        QVERIFY(r.value("cc").toString().isEmpty());

        const auto all = backend.replyContext(true);
        // Own address dropped, Carol kept, Bob not duplicated.
        QCOMPARE(all.value("cc").toString(), QString("Carol <carol@example.com>"));

        backend.selectThread(1); // "Re: Invoice" keeps a single Re:
        QCOMPARE(backend.replyContext(false).value("subject").toString(), QString("Re: Invoice"));
    }

    void testSendValidatesBeforeQueueing() {
        seed();
        Backend backend(m_dir->path());
        const QString err = backend.sendMail({{"accountId", "a"}, {"to", ""}, {"subject", "x"}, {"body", "y"}});
        QVERIFY2(err.contains("recipient"), qPrintable(err));
        QVERIFY(!backend.isSending());
        QVERIFY(!backend.sendMail({{"accountId", "nope"}, {"to", "b@x.io"}}).isEmpty());
    }

    void testAccountsAndSettings() {
        Backend backend(m_dir->path());
        QVERIFY(backend.saveAccount({{"email", "ada@example.com"}, {"imapHost", "127.0.0.1"}, {"imapPort", 1}}).contains("password"));
        QVERIFY(backend.saveAccount({{"email", "not-an-email"}, {"imapHost", "x"}, {"password", "p"}}).contains("email"));
        QCOMPARE(backend.saveAccount({{"email", "ada@example.com"}, {"imapHost", "127.0.0.1"}, {"imapPort", 1}, {"password", "pw"}}), QString());
        QVERIFY(backend.hasAccounts());
        const QString id = backend.accounts().first().toMap().value("id").toString();

        QCOMPARE(backend.saveSettings({{"ai.provider", "anthropic"}, {"ai_key.anthropic", "sk-test"}, {"notify.mode", "important"}}), QString());
        const auto s = backend.loadSettings();
        QCOMPARE(s.value("ai_provider").toString(), QString("anthropic"));
        QVERIFY(s.value("ai_has_key").toMap().value("anthropic").toBool());
        QVERIFY(!s.contains("ai_key.anthropic")); // keys never come back out
        QVERIFY(!backend.saveSettings({{"bogus", "1"}}).isEmpty());

        QVERIFY(backend.accountPreset("gmail").value("oauth").toString() == "oauth_google");
        QCOMPARE(backend.removeAccount(id), QString());
        QVERIFY(!backend.hasAccounts());
    }

    void testAiStreamingIgnoresStaleRequests() {
        seed();
        Backend backend(m_dir->path());
        backend.saveSettings({{"ai.provider", "ollama"}, {"ai.ollama.base_url", "http://127.0.0.1:9"}});
        backend.primaryAction(); // request ai-1 (its real result will be an error, delivered later)
        QVERIFY(backend.isAiBusy());
        QVERIFY(backend.aiDrawerOpen());
        backend.onCoreEvent(R"({"event":"ai_chunk","request_id":"ai-1","text":"• One"})");
        backend.onCoreEvent(R"({"event":"ai_chunk","request_id":"ai-0","text":"stale"})");
        QCOMPARE(backend.aiSummary(), QString("• One"));
        backend.onCoreEvent(R"({"event":"ai_finished","request_id":"ai-1","task":"summarize","text":"• One\n• Two"})");
        QVERIFY(!backend.isAiBusy());
        QCOMPARE(backend.currentThread().value("summary").toString(), QString("• One\n• Two"));

        // The real request against the closed port reports an error for a newer request.
        backend.generateReply("brief");
        QTRY_VERIFY_WITH_TIMEOUT(!backend.aiError().isEmpty(), 5000);
        QVERIFY(backend.aiError().contains("Ollama"));
    }

    void testHtmlIsSanitizedAndAttachmentsListed() {
        seed();
        Backend backend(m_dir->path());
        backend.selectFolder("archive");
        const auto list = backend.threads();
        QVERIFY(list[0].toMap().value("hasAttachments").toBool());
        QVERIFY(list[0].toMap().value("body").toString().isEmpty()); // lists stay light
        backend.selectThread(0);
        auto t = backend.currentThread();
        QCOMPARE(t.value("id").toString(), QString("rich"));
        const QString html = t.value("html").toString();
        QVERIFY(html.contains("your order"));
        QVERIFY(!html.contains("script") && !html.contains("onclick") && !html.contains("track.example"));
        QVERIFY(t.value("hasRemote").toBool());
        QCOMPARE(t.value("body").toString(), QString("Thanks for your order."));
        const auto atts = t.value("attachments").toList();
        QCOMPARE(atts.size(), 1); // the inline logo is not listed
        QCOMPARE(atts[0].toMap().value("filename").toString(), QString("receipt.pdf"));
        QVERIFY(!atts[0].toMap().value("sizeLabel").toString().isEmpty());

        backend.loadRemoteImages();
        QVERIFY(backend.currentThread().value("html").toString().contains("track.example"));
        backend.selectFolder("inbox");
        backend.selectFolder("archive"); // reopening blocks again until trusted
        QVERIFY(!backend.currentThread().value("html").toString().contains("track.example"));
        backend.trustSenderImages();
        QVERIFY(backend.currentThread().value("remoteAllowed").toBool());

        const auto fwd = backend.forwardContext();
        QCOMPARE(fwd.value("subject").toString(), QString("Fwd: Receipt"));
        QVERIFY(fwd.value("quote").toString().contains("Thanks for your order."));
        QCOMPARE(fwd.value("forward").toList().size(), 1);
        QCOMPARE(fwd.value("forward").toList()[0].toMap().value("index").toInt(), 0);
    }

    void testParseMailto() {
        const auto m = Backend::parseMailto("mailto:bob@example.com?cc=c%40x.io&subject=Hello%20there&body=Line%201");
        QCOMPARE(m.value("to").toString(), QString("bob@example.com"));
        QCOMPARE(m.value("cc").toString(), QString("c@x.io"));
        QCOMPARE(m.value("subject").toString(), QString("Hello there"));
        QCOMPARE(m.value("body").toString(), QString("Line 1"));
    }

    void testSendRejectsMissingAttachment() {
        seed();
        Backend backend(m_dir->path());
        const QString err = backend.sendMail({{"accountId", "a"}, {"to", "b@x.io"}, {"subject", "x"}, {"body", "y"},
                                              {"files", QVariantList{"file:///nonexistent/thing.pdf"}}});
        QVERIFY2(err.contains("not found"), qPrintable(err));
        QVERIFY(!backend.isSending());
    }

    void testDateLabel() {
        const QDateTime now(QDate(2026, 12, 6), QTime(15, 0));
        QVERIFY(!Backend::dateLabel(now.addSecs(-3600).toUTC().toString(Qt::ISODate), now).isEmpty());
        QCOMPARE(Backend::dateLabel(now.addDays(-1).toUTC().toString(Qt::ISODate), now), QString("Yesterday"));
        QVERIFY(Backend::dateLabel("garbage", now).isEmpty());
    }

    void testThemeDefaultAccent() {
        Theme theme;
        QVERIFY(!theme.accent().isEmpty());
    }

    void testThemeReadsWholePalette() {
        QTemporaryDir dir;
        QFile file(dir.filePath("colors.toml"));
        QVERIFY(file.open(QIODevice::WriteOnly));
        file.write("mode = \"light\"\naccent = \"#1e66f5\"\nbackground = \"#eff1f5\"\nforeground = \"#4c4f69\"\n");
        file.close();
        bool light = false;
        const auto colors = Theme::readColors(file.fileName(), &light);
        QVERIFY(light);
        QCOMPARE(colors.value("background").toString(), QString("#eff1f5"));
        QCOMPARE(colors.value("accent").toString(), QString("#1e66f5"));
        // Keys the theme leaves out fall back to Gist's own palette.
        QVERIFY(!colors.value("selection").toString().isEmpty());
        QVERIFY(!colors.value("bright_foreground").toString().isEmpty());

        bool dark = true;
        Theme::readColors(dir.filePath("missing.toml"), &dark);
        QVERIFY(!dark);
    }
};

QTEST_MAIN(GistTests)
#include "gist_tests.moc"
