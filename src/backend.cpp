#include "backend.h"

#include <QDBusConnection>
#include <QDBusInterface>
#include <QDBusReply>
#include <QDesktopServices>
#include <QDir>
#include <QJsonArray>
#include <QJsonDocument>
#include <QMetaObject>
#include <QRegularExpression>
#include <QStandardPaths>
#include <QUrl>
#include <QUrlQuery>
#include <atomic>

namespace {

// Passed to reloadThreads() to select by position instead of by message id.
const QString kSelectByPosition = QStringLiteral("\x01");

std::atomic<Backend *> s_instance{nullptr};

void coreEventCallback(const char *eventJson) {
    Backend *b = s_instance.load();
    if (!b || !eventJson)
        return;
    const QString json = QString::fromUtf8(eventJson);
    // Called on a core worker thread: hop to the GUI thread.
    QMetaObject::invokeMethod(b, [b, json]() { b->onCoreEvent(json); }, Qt::QueuedConnection);
}

QVariantMap toUi(const QJsonObject &o, const QHash<QString, QString> &accountColors) {
    QVariantMap m;
    m["id"] = o.value("id").toString();
    m["accountId"] = o.value("account_id").toString();
    m["accountColor"] = accountColors.value(o.value("account_id").toString());
    m["senderName"] = o.value("sender_name").toString();
    m["senderEmail"] = o.value("sender_email").toString();
    m["to"] = o.value("to_addrs").toString();
    m["cc"] = o.value("cc_addrs").toString();
    m["subject"] = o.value("subject").toString();
    m["snippet"] = o.value("snippet").toString();
    m["body"] = o.value("body").toString();
    m["date"] = Backend::dateLabel(o.value("date").toString(), QDateTime::currentDateTime());
    const QDateTime dt = QDateTime::fromString(o.value("date").toString(), Qt::ISODate);
    m["dateFull"] = dt.isValid() ? QLocale().toString(dt.toLocalTime(), "d MMM yyyy, HH:mm") : QString();
    m["folder"] = o.value("folder").toString();
    m["isUnread"] = o.value("is_unread").toBool();
    m["isStarred"] = o.value("is_starred").toBool();
    m["isImportant"] = o.value("is_important").toBool();
    m["hasAttachments"] = o.value("has_attachments").toBool();
    m["summary"] = o.value("summary").toString();
    m["messageId"] = o.value("message_id").toString();
    m["references"] = o.value("references").toString();
    m["threadId"] = o.value("thread_id").toString();
    m["partialPreview"] = o.value("partial").toBool();
    // Conversation rows (list_threads) also say what holds for the whole
    // conversation.
    if (o.contains("count")) {
        m["count"] = o.value("count").toInt();
        m["isUnread"] = o.value("unread").toBool();
        m["isStarred"] = o.value("starred").toBool();
        m["hasAttachments"] = o.value("attachments").toBool();
        QStringList ids;
        for (const auto &v : o.value("ids").toArray())
            ids.append(v.toString());
        m["ids"] = ids;
    }
    return m;
}

QString extractEmail(const QString &addr) {
    static const QRegularExpression angle("<([^>]+)>");
    const auto match = angle.match(addr);
    return (match.hasMatch() ? match.captured(1) : addr).trimmed().toLower();
}

} // namespace

Backend::Backend(const QString &dataDir, QObject *parent) : QObject(parent) {
    QString dir = dataDir;
    if (dir.isEmpty())
        dir = qEnvironmentVariable("GIST_DATA_DIR");
    if (dir.isEmpty())
        dir = QStandardPaths::writableLocation(QStandardPaths::AppDataLocation);
    QDir().mkpath(dir);

    m_core = gist_core_new((dir + "/gist.db").toUtf8().constData());
    if (!m_core) {
        setStatus(tr("Could not open the mail database in %1").arg(dir));
        return;
    }
    s_instance.store(this);
    gist_core_set_callback(m_core, coreEventCallback);

    QDBusConnection::sessionBus().connect(
        "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications",
        "ActionInvoked", this, SLOT(onNotificationAction(uint, QString)));

    const QJsonValue mode = call("get_settings").toObject().value("notify_mode");
    if (mode.isString())
        m_notifyMode = mode.toString();

    reloadAccounts();
    reloadThreads();
    reloadCounts();
}

Backend::~Backend() {
    Backend *self = this;
    s_instance.compare_exchange_strong(self, nullptr);
    if (m_core) {
        gist_core_set_callback(m_core, nullptr);
        gist_core_free(m_core);
        m_core = nullptr;
    }
}

QJsonValue Backend::call(const char *method, const QJsonValue &params, QString *error) const {
    if (!m_core) {
        if (error)
            *error = tr("Mail engine is not available.");
        return QJsonValue(QJsonValue::Undefined);
    }
    QByteArray p;
    if (params.isObject())
        p = QJsonDocument(params.toObject()).toJson(QJsonDocument::Compact);
    else if (params.isArray())
        p = QJsonDocument(params.toArray()).toJson(QJsonDocument::Compact);

    char *raw = gist_core_call(m_core, method, p.isEmpty() ? nullptr : p.constData());
    if (!raw) {
        if (error)
            *error = tr("Mail engine returned no answer.");
        return QJsonValue(QJsonValue::Undefined);
    }
    const QJsonObject reply = QJsonDocument::fromJson(QByteArray(raw)).object();
    gist_core_free_string(raw);
    if (!reply.value("ok").toBool()) {
        if (error)
            *error = reply.value("error").toString();
        return QJsonValue(QJsonValue::Undefined);
    }
    if (error)
        error->clear();
    return reply.value("result");
}

void Backend::start() {
    call("start");
}

// ------------------------------------------------------------------ loading

void Backend::reloadAccounts() {
    m_accounts.clear();
    for (const auto &v : call("list_accounts").toArray()) {
        const QJsonObject o = v.toObject();
        m_accounts.append(QVariantMap{
            {"id", o.value("id").toString()},
            {"name", o.value("name").toString()},
            {"email", o.value("email").toString()},
            {"imapHost", o.value("imap_host").toString()},
            {"imapPort", o.value("imap_port").toInt()},
            {"smtpHost", o.value("smtp_host").toString()},
            {"smtpPort", o.value("smtp_port").toInt()},
            {"username", o.value("username").toString()},
            {"auth", o.value("auth").toString()},
            {"color", o.value("color").toString()},
        });
    }
    emit accountsChanged();
}

void Backend::reloadThreads(const QString &keepId) {
    const QString selected = keepId.isEmpty() ? selectedRow().value("threadId").toString() : keepId;
    const QString previousThread = selectedRow().value("threadId").toString();
    const int previousIndex = m_selectedThreadIndex;

    QHash<QString, QString> colors;
    for (const auto &a : m_accounts)
        colors.insert(a.toMap().value("id").toString(), a.toMap().value("color").toString());

    const QJsonValue list = call("list_threads", QJsonObject{
        {"folder", m_activeFolder}, {"query", m_searchQuery}, {"limit", 1000}});
    m_threads.clear();
    for (const auto &v : list.toArray())
        m_threads.append(toUi(v.toObject(), colors));

    int index = -1;
    for (int i = 0; i < m_threads.size() && !selected.isEmpty(); ++i) {
        const QVariantMap t = m_threads[i].toMap();
        if (t.value("threadId").toString() == selected || t.value("ids").toStringList().contains(selected)) {
            index = i;
            break;
        }
    }
    // The selected conversation left this view (archived, deleted): stay at
    // the same position so j/k flow continues naturally.
    if (index < 0 && !m_threads.isEmpty())
        index = qBound(0, previousIndex, int(m_threads.size()) - 1);
    if (m_threads.isEmpty())
        index = -1;

    m_selectedThreadIndex = index;
    const QString nowThread = selectedRow().value("threadId").toString();
    emit threadsChanged();
    emit selectedThreadIndexChanged();
    if (nowThread != previousThread) {
        m_openId.clear();
        loadConversation(keepId);
        loadCurrentAi();
        loadDetail();
    } else {
        // Same conversation: new replies may have arrived. Keep what is open,
        // unless a specific message was asked for.
        const QString open = m_openId;
        loadConversation(keepId.isEmpty() ? open : keepId);
        if (m_openId != open) {
            loadCurrentAi();
            loadDetail();
        }
        emit currentThreadChanged();
    }
}

QVariantMap Backend::selectedRow() const {
    if (m_selectedThreadIndex < 0 || m_selectedThreadIndex >= m_threads.size())
        return {};
    return m_threads[m_selectedThreadIndex].toMap();
}

void Backend::loadConversation(const QString &preferId) {
    m_conversation.clear();
    const QVariantMap row = selectedRow();
    if (row.isEmpty()) {
        m_openId.clear();
        return;
    }
    QHash<QString, QString> colors;
    for (const auto &a : m_accounts)
        colors.insert(a.toMap().value("id").toString(), a.toMap().value("color").toString());
    const QJsonValue list = call("get_thread", QJsonObject{
        {"thread_id", row.value("threadId").toString()}, {"trash", m_activeFolder == "trash"}});
    for (const auto &v : list.toArray())
        m_conversation.append(toUi(v.toObject(), colors));
    if (m_conversation.isEmpty())
        m_conversation.append(row); // not stored any more; show what the list has

    auto has = [this](const QString &id) {
        for (const auto &v : m_conversation)
            if (v.toMap().value("id").toString() == id)
                return true;
        return false;
    };
    if (!preferId.isEmpty() && has(preferId)) {
        m_openId = preferId;
        return;
    }
    // Open the first unread message, else the newest one you did not send,
    // else the newest.
    m_openId.clear();
    for (const auto &v : m_conversation) {
        const QVariantMap m = v.toMap();
        if (m.value("isUnread").toBool()) {
            m_openId = m.value("id").toString();
            return;
        }
    }
    for (auto it = m_conversation.crbegin(); it != m_conversation.crend(); ++it) {
        if (it->toMap().value("folder").toString() != "sent") {
            m_openId = it->toMap().value("id").toString();
            return;
        }
    }
    m_openId = m_conversation.last().toMap().value("id").toString();
}

QStringList Backend::actionIds() const {
    // In a folder: the conversation's messages in that folder. In Starred:
    // everything except what you sent.
    QStringList ids;
    for (const auto &v : m_conversation) {
        const QVariantMap m = v.toMap();
        const QString folder = m.value("folder").toString();
        if (m_activeFolder == "starred" ? folder != "sent" && folder != "trash" : folder == m_activeFolder)
            ids.append(m.value("id").toString());
    }
    if (ids.isEmpty())
        ids = selectedRow().value("ids").toStringList();
    return ids;
}

void Backend::reloadCounts() {
    const QJsonObject c = call("counts").toObject();
    m_unread = c.value("inbox_unread").toInt();
    m_starred = c.value("starred").toInt();
    emit countsChanged();
}

QVariantMap Backend::currentThread() const {
    const QVariantMap row = selectedRow();
    if (row.isEmpty())
        return {};
    QVariantMap t = row;
    for (const auto &v : m_conversation) {
        const QVariantMap m = v.toMap();
        if (m.value("id").toString() == m_openId) {
            for (auto it = m.cbegin(); it != m.cend(); ++it)
                t.insert(it.key(), it.value());
            break;
        }
    }
    // The star and the unread state belong to the conversation.
    t["isStarred"] = row.value("isStarred");
    t["isUnread"] = row.value("isUnread");
    t["count"] = row.value("count");
    if (m_detail.value("id") == t.value("id")) {
        for (auto it = m_detail.cbegin(); it != m_detail.cend(); ++it)
            t.insert(it.key(), it.value());
    }
    return t;
}

void Backend::loadDetail(bool allowRemote) {
    m_detail.clear();
    const QString id = m_openId;
    if (!id.isEmpty()) {
        const QJsonObject d = call("get_message", QJsonObject{{"id", id}, {"allow_remote", allowRemote}}).toObject();
        if (!d.isEmpty()) {
            QVariantList atts;
            for (const auto &v : d.value("attachments").toArray()) {
                const QJsonObject a = v.toObject();
                atts.append(QVariantMap{
                    {"index", a.value("index").toInt()},
                    {"filename", a.value("filename").toString()},
                    {"mime", a.value("mime").toString()},
                    {"size", a.value("size").toDouble()},
                    {"sizeLabel", sizeLabel(qint64(a.value("size").toDouble()))},
                });
            }
            m_detail = {
                {"id", id},
                {"body", d.value("body").toString()},
                {"html", d.value("html").toString()},
                {"hasRemote", d.value("has_remote").toBool()},
                {"remoteAllowed", d.value("remote_allowed").toBool()},
                {"senderTrusted", d.value("sender_trusted").toBool()},
                {"attachments", atts},
                {"partial", d.value("partial").toBool()},
                {"loadError", QString()},
            };
        }
    }
    emit currentThreadChanged();
}

void Backend::retryLoad() {
    loadDetail(m_detail.value("remoteAllowed").toBool());
}

QString Backend::currentId() const {
    return m_openId;
}

void Backend::loadCurrentAi() {
    // Switching threads abandons any request in flight for the old one.
    m_aiRequestId.clear();
    m_aiBusy = false;
    m_aiSummary = currentThread().value("summary").toString();
    m_aiDraft.clear();
    m_aiAnswer.clear();
    m_aiError.clear();
    emit aiChanged();
}

void Backend::setStatus(const QString &msg) {
    if (m_statusMessage == msg)
        return;
    m_statusMessage = msg;
    emit statusMessageChanged();
}

// --------------------------------------------------------------- navigation

void Backend::setSearchQuery(const QString &query) {
    if (m_searchQuery == query)
        return;
    m_searchQuery = query;
    emit searchQueryChanged();
    m_selectedThreadIndex = 0;
    reloadThreads(kSelectByPosition); // select the first match
}

void Backend::selectFolder(const QString &folder) {
    if (m_activeFolder == folder)
        return;
    m_activeFolder = folder;
    m_selectedThreadIndex = 0;
    emit activeFolderChanged();
    reloadThreads(kSelectByPosition);
}

void Backend::selectThread(int index) {
    if (index < 0 || index >= m_threads.size())
        return;
    const bool changed = index != m_selectedThreadIndex;
    m_selectedThreadIndex = index;
    emit selectedThreadIndexChanged();
    if (changed) {
        loadConversation();
        loadCurrentAi();
        loadDetail();
    }
    markConversationRead();
}

void Backend::markConversationRead() {
    QStringList unread;
    for (int i = 0; i < m_conversation.size(); ++i) {
        QVariantMap m = m_conversation[i].toMap();
        if (m.value("isUnread").toBool()) {
            unread.append(m.value("id").toString());
            m["isUnread"] = false;
            m_conversation[i] = m;
        }
    }
    QVariantMap row = selectedRow();
    if (unread.isEmpty() && !row.value("isUnread").toBool())
        return;
    if (!unread.isEmpty())
        call("set_read", QJsonObject{{"ids", QJsonArray::fromStringList(unread)}, {"read", true}});
    row["isUnread"] = false;
    m_threads[m_selectedThreadIndex] = row;
    emit threadsChanged();
    emit currentThreadChanged();
    reloadCounts();
}

void Backend::openMessage(const QString &id) {
    if (id == m_openId)
        return;
    for (const auto &v : m_conversation) {
        if (v.toMap().value("id").toString() == id) {
            m_openId = id;
            loadCurrentAi();
            loadDetail();
            return;
        }
    }
}

void Backend::stepMessage(int delta) {
    for (int i = 0; i < m_conversation.size(); ++i) {
        if (m_conversation[i].toMap().value("id").toString() == m_openId) {
            const int next = i + delta;
            if (next >= 0 && next < m_conversation.size())
                openMessage(m_conversation[next].toMap().value("id").toString());
            return;
        }
    }
}

void Backend::nextThread() {
    if (m_selectedThreadIndex + 1 < m_threads.size())
        selectThread(m_selectedThreadIndex + 1);
}

void Backend::previousThread() {
    if (m_selectedThreadIndex > 0)
        selectThread(m_selectedThreadIndex - 1);
}

void Backend::setAiDrawerOpen(bool open) {
    if (m_aiDrawerOpen == open)
        return;
    m_aiDrawerOpen = open;
    emit aiDrawerOpenChanged();
}

void Backend::setAiDraft(const QString &draft) {
    if (m_aiDraft == draft)
        return;
    m_aiDraft = draft;
    emit aiChanged();
}

// ------------------------------------------------------------------ actions

void Backend::toggleStarCurrent() {
    const QVariantMap row = selectedRow();
    if (row.isEmpty())
        return;
    // Starring stars the open message; unstarring clears every star of the
    // conversation, so it leaves Starred.
    QJsonObject p{{"starred", !row.value("isStarred").toBool()}};
    if (row.value("isStarred").toBool()) {
        QStringList starred;
        for (const auto &v : m_conversation)
            if (v.toMap().value("isStarred").toBool())
                starred.append(v.toMap().value("id").toString());
        p["ids"] = QJsonArray::fromStringList(starred);
    } else {
        p["id"] = m_openId;
    }
    QString err;
    call("set_starred", p, &err);
    if (!err.isEmpty())
        setStatus(err);
    reloadThreads();
    reloadCounts();
}

void Backend::toggleReadCurrent() {
    const QVariantMap row = selectedRow();
    if (row.isEmpty())
        return;
    if (row.value("isUnread").toBool()) {
        markConversationRead();
        return;
    }
    call("set_read", QJsonObject{{"id", m_openId}, {"read", false}});
    reloadThreads();
    reloadCounts();
}

void Backend::moveCurrent(const char *method, const QString &folder, const QString &status) {
    const QStringList ids = actionIds();
    if (ids.isEmpty())
        return;
    QString err;
    QJsonObject p{{"ids", QJsonArray::fromStringList(ids)}};
    if (!folder.isEmpty())
        p["folder"] = folder;
    call(method, p, &err);
    setStatus(err.isEmpty() ? status : err);
    reloadThreads(kSelectByPosition);
    reloadCounts();
}

void Backend::archiveCurrent() {
    if (m_activeFolder == "archive")
        return;
    moveCurrent("move", "archive", tr("Moved to Archive"));
}

void Backend::deleteCurrent() {
    const bool permanent = m_activeFolder == "trash";
    moveCurrent("delete", {}, permanent ? tr("Deleted permanently") : tr("Moved to Trash"));
}

void Backend::moveCurrentToInbox() {
    moveCurrent("move", "inbox", tr("Moved to Inbox"));
}

void Backend::loadRemoteImages() {
    loadDetail(true);
}

void Backend::trustSenderImages() {
    const QString email = currentThread().value("senderEmail").toString();
    QString err;
    call("trust_sender_images", QJsonObject{{"email", email}}, &err);
    if (!err.isEmpty())
        setStatus(err);
    loadDetail();
}

void Backend::openAttachment(int index) {
    const QString id = currentId();
    if (id.isEmpty())
        return;
    setStatus(tr("Opening attachment…"));
    call("attachment", QJsonObject{{"request_id", "open"}, {"action", "open"}, {"message_id", id}, {"index", index}});
}

void Backend::saveAttachment(int index, const QUrl &destination) {
    const QString id = currentId();
    if (id.isEmpty() || !destination.isLocalFile())
        return;
    call("attachment", QJsonObject{{"request_id", "save"}, {"action", "save"}, {"message_id", id},
                                   {"index", index}, {"path", destination.toLocalFile()}});
}

QString Backend::sizeLabel(qint64 bytes) {
    return QLocale().formattedDataSize(bytes, 1, QLocale::DataSizeTraditionalFormat);
}

void Backend::refresh() {
    if (m_accounts.isEmpty()) {
        setStatus(tr("Add an account to start syncing."));
        return;
    }
    call("sync");
}

// ----------------------------------------------------------------------- AI

void Backend::startAi(const QString &task, const QVariantMap &extra) {
    const QString id = currentId();
    if (id.isEmpty())
        return;
    m_aiRequestId = QString("ai-%1").arg(++m_aiSeq);
    m_aiTask = task;
    m_aiMessageId = id;
    m_aiBusy = true;
    m_aiError.clear();
    if (task == "summarize")
        m_aiSummary.clear();
    else if (task == "reply")
        m_aiDraft.clear();
    else
        m_aiAnswer.clear();
    setAiDrawerOpen(true);
    emit aiChanged();

    QJsonObject p = QJsonObject::fromVariantMap(extra);
    p["request_id"] = m_aiRequestId;
    p["task"] = task;
    p["message_id"] = id;
    QString err;
    call("ai", p, &err);
    if (!err.isEmpty()) {
        m_aiBusy = false;
        m_aiError = err;
        emit aiChanged();
    }
}

void Backend::primaryAction() {
    // A cached summary is shown instantly; Space again regenerates it.
    if (!m_aiSummary.isEmpty() && !m_aiDrawerOpen) {
        setAiDrawerOpen(true);
        return;
    }
    startAi("summarize");
}

void Backend::generateReply(const QString &tone) {
    startAi("reply", {{"tone", tone}});
}

void Backend::askAi(const QString &question) {
    if (question.trimmed().isEmpty())
        return;
    startAi("ask", {{"question", question.trimmed()}});
}

// ------------------------------------------------------------------ compose

QVariantMap Backend::replyContext(bool replyAll) const {
    const QVariantMap t = currentThread();
    if (t.isEmpty())
        return {};

    QString accountId = t.value("accountId").toString();
    QSet<QString> own;
    for (const auto &a : m_accounts)
        own.insert(a.toMap().value("email").toString().toLower());

    QStringList to;
    const bool fromMe = own.contains(t.value("senderEmail").toString().toLower());
    if (fromMe) // replying to your own sent mail goes to its recipients
        to << t.value("to").toString();
    else
        to << QString("%1 <%2>").arg(t.value("senderName").toString(), t.value("senderEmail").toString());

    QStringList cc;
    if (replyAll) {
        const QString others = fromMe ? t.value("cc").toString()
                                      : t.value("to").toString() + "," + t.value("cc").toString();
        QSet<QString> seen;
        for (const QString &r : to)
            seen.insert(extractEmail(r));
        for (const QString &part : others.split(',', Qt::SkipEmptyParts)) {
            const QString email = extractEmail(part);
            if (email.isEmpty() || own.contains(email) || seen.contains(email))
                continue;
            seen.insert(email);
            cc << part.trimmed();
        }
    }

    QString subject = t.value("subject").toString();
    if (!subject.startsWith("re:", Qt::CaseInsensitive))
        subject = "Re: " + subject;

    QStringList quoted;
    for (const QString &line : t.value("body").toString().split('\n'))
        quoted << (line.startsWith('>') ? ">" + line : "> " + line);

    const QString messageId = t.value("messageId").toString();
    return {
        {"accountId", accountId},
        {"to", to.join(", ")},
        {"cc", cc.join(", ")},
        {"subject", subject},
        {"inReplyTo", messageId},
        {"references", (t.value("references").toString() + " " + messageId).trimmed()},
        {"quote", tr("On %1, %2 wrote:").arg(t.value("dateFull").toString(), t.value("senderName").toString())
                      + "\n" + quoted.join('\n')},
    };
}

QVariantMap Backend::forwardContext() const {
    const QVariantMap t = currentThread();
    if (t.isEmpty())
        return {};
    QString subject = t.value("subject").toString();
    if (!subject.startsWith("fwd:", Qt::CaseInsensitive) && !subject.startsWith("fw:", Qt::CaseInsensitive))
        subject = "Fwd: " + subject;
    const QString header = tr("---------- Forwarded message ----------") + "\n"
                           + tr("From: %1 <%2>").arg(t.value("senderName").toString(), t.value("senderEmail").toString()) + "\n"
                           + tr("Date: %1").arg(t.value("dateFull").toString()) + "\n"
                           + tr("Subject: %1").arg(t.value("subject").toString()) + "\n"
                           + tr("To: %1").arg(t.value("to").toString()) + "\n";
    QVariantList forward;
    for (const auto &a : t.value("attachments").toList()) {
        const QVariantMap m = a.toMap();
        forward.append(QVariantMap{{"messageId", t.value("id")}, {"index", m.value("index")},
                                   {"filename", m.value("filename")}, {"sizeLabel", m.value("sizeLabel")}});
    }
    return {
        {"accountId", t.value("accountId")},
        {"subject", subject},
        {"quote", header + "\n" + t.value("body").toString()},
        {"forward", forward},
    };
}

QVariantMap Backend::parseMailto(const QString &link) {
    const QUrl url(link);
    QVariantMap out{{"to", QUrl::fromPercentEncoding(url.path().toUtf8())}};
    const QUrlQuery q(url);
    for (const auto &item : q.queryItems(QUrl::FullyDecoded)) {
        const QString key = item.first.toLower();
        if (key == "to")
            out["to"] = out["to"].toString().isEmpty() ? item.second : out["to"].toString() + ", " + item.second;
        else if (key == "cc" || key == "bcc" || key == "subject" || key == "body")
            out[key] = item.second;
    }
    return out;
}

QString Backend::sendMail(const QVariantMap &mail) {
    if (m_sending)
        return tr("Still sending the previous message.");
    QJsonObject p{
        {"request_id", "send"},
        {"account_id", mail.value("accountId").toString()},
        {"to", mail.value("to").toString()},
        {"cc", mail.value("cc").toString()},
        {"bcc", mail.value("bcc").toString()},
        {"subject", mail.value("subject").toString()},
        {"body", mail.value("body").toString()},
        {"in_reply_to", mail.value("inReplyTo").toString()},
        {"references", mail.value("references").toString()},
    };
    QJsonArray files;
    for (const auto &f : mail.value("files").toList()) {
        const QUrl u(f.toString());
        files.append(u.isLocalFile() ? u.toLocalFile() : f.toString());
    }
    p["attachments"] = files;
    QJsonArray forward;
    for (const auto &f : mail.value("forward").toList()) {
        const QVariantMap m = f.toMap();
        forward.append(QJsonObject{{"message_id", m.value("messageId").toString()}, {"index", m.value("index").toInt()}});
    }
    p["forward"] = forward;
    QString err;
    call("send", p, &err);
    if (!err.isEmpty())
        return err;
    m_sending = true;
    emit isSendingChanged();
    setStatus(tr("Sending…"));
    return {};
}

// --------------------------------------------------------- accounts/settings

QVariantMap Backend::accountPreset(const QString &provider) const {
    // imap host, imap port, smtp host, smtp port, oauth auth kind
    static const QHash<QString, QVariantMap> presets{
        {"gmail", {{"imapHost", "imap.gmail.com"}, {"imapPort", 993}, {"smtpHost", "smtp.gmail.com"}, {"smtpPort", 465}, {"oauth", "oauth_google"}}},
        {"microsoft", {{"imapHost", "outlook.office365.com"}, {"imapPort", 993}, {"smtpHost", "smtp.office365.com"}, {"smtpPort", 587}, {"oauth", "oauth_microsoft"}}},
        {"fastmail", {{"imapHost", "imap.fastmail.com"}, {"imapPort", 993}, {"smtpHost", "smtp.fastmail.com"}, {"smtpPort", 465}}},
        {"icloud", {{"imapHost", "imap.mail.me.com"}, {"imapPort", 993}, {"smtpHost", "smtp.mail.me.com"}, {"smtpPort", 587}}},
        {"yahoo", {{"imapHost", "imap.mail.yahoo.com"}, {"imapPort", 993}, {"smtpHost", "smtp.mail.yahoo.com"}, {"smtpPort", 465}}},
    };
    return presets.value(provider, {{"imapHost", ""}, {"imapPort", 993}, {"smtpHost", ""}, {"smtpPort", 465}});
}

static QJsonObject accountJson(const QVariantMap &a) {
    return QJsonObject{
        {"id", a.value("id").toString()},
        {"name", a.value("name").toString()},
        {"email", a.value("email").toString()},
        {"imap_host", a.value("imapHost").toString()},
        {"imap_port", a.value("imapPort").toInt() > 0 ? a.value("imapPort").toInt() : 993},
        {"smtp_host", a.value("smtpHost").toString()},
        {"smtp_port", a.value("smtpPort").toInt() > 0 ? a.value("smtpPort").toInt() : 465},
        {"username", a.value("username").toString()},
        {"auth", a.value("auth").toString().isEmpty() ? QString("password") : a.value("auth").toString()},
        {"password", a.value("password").toString()},
    };
}

QString Backend::saveAccount(const QVariantMap &account) {
    QString err;
    const QJsonObject saved = call("save_account", accountJson(account), &err).toObject();
    if (!err.isEmpty())
        return err;
    reloadAccounts();
    setStatus(tr("Connecting to %1…").arg(saved.value("email").toString()));
    return {};
}

QString Backend::beginOAuth(const QVariantMap &account) {
    QString err;
    const QJsonObject r = call("oauth_begin", accountJson(account), &err).toObject();
    if (!err.isEmpty())
        return err;
    const QUrl url(r.value("url").toString());
    if (!QDesktopServices::openUrl(url))
        return tr("Could not open a browser. Visit this address to sign in:\n%1").arg(url.toString());
    setStatus(tr("Waiting for browser sign-in…"));
    return {};
}

QString Backend::removeAccount(const QString &id) {
    QString err;
    call("remove_account", QJsonObject{{"id", id}}, &err);
    if (!err.isEmpty())
        return err;
    reloadAccounts();
    reloadThreads();
    reloadCounts();
    return {};
}

QVariantMap Backend::loadSettings() {
    return call("get_settings").toObject().toVariantMap();
}

QString Backend::saveSettings(const QVariantMap &settings) {
    QString err;
    call("set_settings", QJsonObject::fromVariantMap(settings), &err);
    if (err.isEmpty() && settings.contains("notify.mode"))
        m_notifyMode = settings.value("notify.mode").toString();
    return err;
}

// ------------------------------------------------------------------- events

void Backend::onCoreEvent(const QString &eventJson) {
    const QJsonObject o = QJsonDocument::fromJson(eventJson.toUtf8()).object();
    const QString event = o.value("event").toString();
    const QString accountId = o.value("account_id").toString();

    if (event == "sync_started") {
        m_syncingAccounts.insert(accountId);
        emit isSyncingChanged();
        setStatus(tr("Syncing…"));
    } else if (event == "sync_finished") {
        m_syncingAccounts.remove(accountId);
        emit isSyncingChanged();
        const int n = o.value("new").toInt();
        setStatus(n > 0 ? tr("%1: %n new message(s)", nullptr, n).arg(o.value("email").toString())
                        : tr("Up to date"));
        reloadThreads();
        reloadCounts();
    } else if (event == "sync_progress") {
        // Show mail as it arrives instead of after the whole account has synced.
        const QString folder = o.value("folder").toString();
        static const QHash<QString, const char *> names{
            {"inbox", QT_TR_NOOP("Inbox")}, {"starred", QT_TR_NOOP("Starred")}, {"sent", QT_TR_NOOP("Sent")},
            {"archive", QT_TR_NOOP("Archive")}, {"trash", QT_TR_NOOP("Trash")}};
        setStatus(tr("Syncing %1: %2 of %3")
                      .arg(tr(names.value(folder, "Inbox")))
                      .arg(o.value("done").toInt())
                      .arg(o.value("total").toInt()));
        if (folder == m_activeFolder || m_activeFolder == "starred")
            reloadThreads();
        reloadCounts();
    } else if (event == "message_loaded") {
        // The rest of a message synced as a preview has arrived.
        const QString id = o.value("id").toString();
        if (id == currentId())
            loadDetail(m_detail.value("remoteAllowed").toBool());
        reloadThreads();
    } else if (event == "message_load_error") {
        if (o.value("id").toString() == currentId()) {
            m_detail.insert("loadError", o.value("error").toString());
            emit currentThreadChanged();
        }
    } else if (event == "sync_error") {
        m_syncingAccounts.remove(accountId);
        emit isSyncingChanged();
        setStatus(o.value("error").toString());
        reloadThreads();
    } else if (event == "new_mail") {
        notifyNewMail(o);
    } else if (event == "ai_chunk" || event == "ai_finished" || event == "ai_error") {
        if (o.value("request_id").toString() != m_aiRequestId)
            return; // stale request for a thread no longer shown
        QString *target = m_aiTask == "summarize" ? &m_aiSummary : m_aiTask == "reply" ? &m_aiDraft : &m_aiAnswer;
        if (event == "ai_chunk") {
            target->append(o.value("text").toString());
        } else if (event == "ai_finished") {
            *target = o.value("text").toString();
            m_aiBusy = false;
            if (m_aiTask == "summarize") {
                for (QVariantList *list : {&m_threads, &m_conversation}) {
                    for (int i = 0; i < list->size(); ++i) {
                        QVariantMap t = (*list)[i].toMap();
                        if (t.value("id").toString() == m_aiMessageId) {
                            t["summary"] = *target;
                            (*list)[i] = t;
                        }
                    }
                }
            }
        } else {
            m_aiBusy = false;
            m_aiError = o.value("error").toString();
        }
        emit aiChanged();
    } else if (event == "send_finished") {
        m_sending = false;
        emit isSendingChanged();
        setStatus(tr("Message sent"));
        emit sendFinished();
        // A reply joins its conversation in every folder.
        reloadThreads();
    } else if (event == "send_error") {
        m_sending = false;
        emit isSendingChanged();
        setStatus(o.value("error").toString());
        emit sendFailed(o.value("error").toString());
    } else if (event == "oauth_finished") {
        reloadAccounts();
        setStatus(tr("Signed in as %1. Syncing…").arg(o.value("email").toString()));
        emit oauthFinished(o.value("email").toString());
    } else if (event == "oauth_error") {
        setStatus(o.value("error").toString());
        emit oauthFailed(o.value("error").toString());
    } else if (event == "attachment_ready") {
        const QString path = o.value("path").toString();
        if (o.value("action").toString() == "open") {
            if (!QDesktopServices::openUrl(QUrl::fromLocalFile(path)))
                setStatus(tr("No application to open %1").arg(path));
            else
                setStatus({});
        } else {
            setStatus(tr("Saved to %1").arg(path));
        }
    } else if (event == "attachment_error") {
        setStatus(o.value("error").toString());
    } else if (event == "status") {
        setStatus(o.value("message").toString());
    }
}

void Backend::notifyNewMail(const QJsonObject &event) {
    if (m_notifyMode == "off")
        return;
    QList<QJsonObject> items;
    for (const auto &v : event.value("messages").toArray()) {
        const QJsonObject m = v.toObject();
        if (m_notifyMode == "all" || m.value("important").toBool())
            items.append(m);
    }
    if (items.isEmpty())
        return;

    QDBusInterface notifications("org.freedesktop.Notifications", "/org/freedesktop/Notifications",
                                 "org.freedesktop.Notifications", QDBusConnection::sessionBus());
    if (!notifications.isValid())
        return;

    QString summary, body, target;
    if (items.size() == 1) {
        summary = items[0].value("sender").toString();
        body = items[0].value("subject").toString() + "\n" + items[0].value("snippet").toString();
        target = items[0].value("id").toString();
    } else {
        summary = tr("%n new message(s)", nullptr, int(items.size()));
        QStringList lines;
        for (const auto &m : items.mid(0, 4))
            lines << m.value("sender").toString() + ": " + m.value("subject").toString();
        body = lines.join('\n');
        target = items[0].value("id").toString();
    }
    // Plain text: notification servers may interpret markup in the body.
    body = body.toHtmlEscaped();

    QVariantMap hints{{"desktop-entry", "gist"}, {"category", "email.arrived"}};
    if (std::any_of(items.begin(), items.end(), [](const QJsonObject &m) { return m.value("important").toBool(); }))
        hints["urgency"] = QVariant::fromValue<uchar>(2);

    QDBusReply<uint> reply = notifications.call(
        "Notify", QString("Gist"), uint(0), QString("gist-mail"), summary, body,
        QStringList{"default", tr("Open")}, hints, int(-1));
    if (reply.isValid())
        m_notifications.insert(reply.value(), target);
}

void Backend::onNotificationAction(uint id, const QString &action) {
    if (!m_notifications.contains(id))
        return;
    const QString messageId = m_notifications.take(id);
    if (action != "default")
        return;
    m_searchQuery.clear();
    emit searchQueryChanged();
    if (m_activeFolder != "inbox") {
        m_activeFolder = "inbox";
        emit activeFolderChanged();
    }
    reloadThreads(messageId);
    emit activateRequested();
}

void Backend::Open(const QString &link) {
    emit activateRequested();
    if (link.startsWith("mailto:", Qt::CaseInsensitive))
        emit mailtoRequested(link);
}

// ------------------------------------------------------------------ helpers

QString Backend::dateLabel(const QString &rfc3339, const QDateTime &now) {
    const QDateTime dt = QDateTime::fromString(rfc3339, Qt::ISODate);
    if (!dt.isValid())
        return {};
    const QDateTime local = dt.toLocalTime();
    const QDate today = now.date();
    if (local.date() == today)
        return QLocale().toString(local.time(), QLocale::ShortFormat);
    if (local.date() == today.addDays(-1))
        return tr("Yesterday");
    if (local.date().year() == today.year())
        return QLocale().toString(local.date(), "d MMM");
    return QLocale().toString(local.date(), QLocale::ShortFormat);
}
