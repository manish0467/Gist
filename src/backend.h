#pragma once

#include <QDateTime>
#include <QJsonObject>
#include <QJsonValue>
#include <QHash>
#include <QSet>
#include <QTimer>
#include <QUrl>
#include <QObject>
#include <QString>
#include <QVariantList>
#include <QVariantMap>

#include "gist_core.h"

// Bridges the Rust core (gist_core.h) to QML. All mail state lives in the
// core's SQLite store; this class keeps the current view of it.
class Backend : public QObject {
    Q_OBJECT
    // Only Open() is exported on D-Bus (see main.cpp: one Gist per session).
    Q_CLASSINFO("D-Bus Interface", "io.github.manish0467.GistMail")
    Q_PROPERTY(QString activeFolder READ activeFolder NOTIFY activeFolderChanged)
    Q_PROPERTY(int unreadCount READ unreadCount NOTIFY countsChanged)
    Q_PROPERTY(int starredCount READ starredCount NOTIFY countsChanged)
    Q_PROPERTY(int snoozedCount READ snoozedCount NOTIFY countsChanged)
    Q_PROPERTY(int importantUnread READ importantUnread NOTIFY countsChanged)
    Q_PROPERTY(int otherUnread READ otherUnread NOTIFY countsChanged)
    // The account shown, or "" for every account.
    Q_PROPERTY(QString activeAccount READ activeAccount NOTIFY activeAccountChanged)
    // The Inbox is split into "important" (people) and "other" (lists,
    // newsletters, machines) unless splitInbox is off.
    Q_PROPERTY(bool splitInbox READ splitInbox NOTIFY categoryChanged)
    Q_PROPERTY(QString category READ category NOTIFY categoryChanged)
    // True when the list shows one side of the split Inbox.
    Q_PROPERTY(bool categoryShown READ categoryShown NOTIFY categoryChanged)
    // What Undo would take back ("Moved to Archive"), or "" when nothing.
    Q_PROPERTY(QString undoLabel READ undoLabel NOTIFY undoChanged)
    Q_PROPERTY(QVariantList accounts READ accounts NOTIFY accountsChanged)
    Q_PROPERTY(bool hasAccounts READ hasAccounts NOTIFY accountsChanged)
    Q_PROPERTY(QVariantList threads READ threads NOTIFY threadsChanged)
    Q_PROPERTY(int selectedThreadIndex READ selectedThreadIndex NOTIFY selectedThreadIndexChanged)
    // The selected conversation's row merged with the message open in it.
    Q_PROPERTY(QVariantMap currentThread READ currentThread NOTIFY currentThreadChanged)
    // The selected conversation's messages, oldest first.
    Q_PROPERTY(QVariantList conversation READ conversation NOTIFY currentThreadChanged)
    Q_PROPERTY(QString searchQuery READ searchQuery WRITE setSearchQuery NOTIFY searchQueryChanged)
    Q_PROPERTY(bool isAiBusy READ isAiBusy NOTIFY aiChanged)
    Q_PROPERTY(QString aiSummary READ aiSummary NOTIFY aiChanged)
    Q_PROPERTY(QString aiDraft READ aiDraft WRITE setAiDraft NOTIFY aiChanged)
    Q_PROPERTY(QString aiAnswer READ aiAnswer NOTIFY aiChanged)
    Q_PROPERTY(QString aiError READ aiError NOTIFY aiChanged)
    Q_PROPERTY(bool aiDrawerOpen READ aiDrawerOpen WRITE setAiDrawerOpen NOTIFY aiDrawerOpenChanged)
    Q_PROPERTY(QString statusMessage READ statusMessage NOTIFY statusMessageChanged)
    Q_PROPERTY(bool isSyncing READ isSyncing NOTIFY isSyncingChanged)
    Q_PROPERTY(bool isSending READ isSending NOTIFY isSendingChanged)

public:
    // dataDir defaults to $GIST_DATA_DIR or the XDG data location.
    explicit Backend(const QString &dataDir = {}, QObject *parent = nullptr);
    ~Backend() override;

    QString activeFolder() const { return m_activeFolder; }
    int unreadCount() const { return m_unread; }
    int starredCount() const { return m_starred; }
    int snoozedCount() const { return m_snoozed; }
    int importantUnread() const { return m_importantUnread; }
    int otherUnread() const { return m_otherUnread; }
    QString activeAccount() const { return m_activeAccount; }
    bool splitInbox() const { return m_splitInbox; }
    QString category() const { return m_category; }
    bool categoryShown() const;
    QString undoLabel() const { return m_undoLabel; }
    QVariantList accounts() const { return m_accounts; }
    bool hasAccounts() const { return !m_accounts.isEmpty(); }
    QVariantList threads() const { return m_threads; }
    int selectedThreadIndex() const { return m_selectedThreadIndex; }
    QVariantMap currentThread() const;
    QVariantList conversation() const { return m_conversation; }
    QString searchQuery() const { return m_searchQuery; }
    void setSearchQuery(const QString &query);
    bool isAiBusy() const { return m_aiBusy; }
    QString aiSummary() const { return m_aiSummary; }
    QString aiDraft() const { return m_aiDraft; }
    void setAiDraft(const QString &draft);
    QString aiAnswer() const { return m_aiAnswer; }
    QString aiError() const { return m_aiError; }
    bool aiDrawerOpen() const { return m_aiDrawerOpen; }
    void setAiDrawerOpen(bool open);
    QString statusMessage() const { return m_statusMessage; }
    bool isSyncing() const { return !m_syncingAccounts.isEmpty(); }
    bool isSending() const { return m_sending; }

    // Starts background sync and IDLE listeners for all accounts.
    Q_INVOKABLE void start();

    Q_INVOKABLE void selectFolder(const QString &folder);
    // "" shows every account.
    Q_INVOKABLE void selectAccount(const QString &id);
    Q_INVOKABLE void selectAccountAt(int index); // -1: every account
    Q_INVOKABLE void setCategory(const QString &category);
    Q_INVOKABLE void selectThread(int index);
    Q_INVOKABLE void nextThread();
    Q_INVOKABLE void previousThread();
    // Opens another message of the selected conversation.
    Q_INVOKABLE void openMessage(const QString &id);
    // Opens the next or previous message of the conversation (+1 / -1).
    Q_INVOKABLE void stepMessage(int delta);
    Q_INVOKABLE void toggleStarCurrent();
    Q_INVOKABLE void toggleReadCurrent();
    Q_INVOKABLE void archiveCurrent();
    Q_INVOKABLE void deleteCurrent();
    Q_INVOKABLE void moveCurrentToInbox();
    Q_INVOKABLE void refresh();
    // Takes back the last archive, delete, move or snooze, or a message
    // still waiting to be sent.
    Q_INVOKABLE void undo();

    // Snooze: hides the conversation from the Inbox until `until` (Unix time).
    Q_INVOKABLE QVariantList snoozeChoices() const;
    Q_INVOKABLE void snoozeCurrent(qint64 until);
    Q_INVOKABLE void unsnoozeCurrent();
    // The presets offered at `now`: label, when (a short date), until.
    static QVariantList snoozePresets(const QDateTime &now);
    static QString snoozeLabel(qint64 until, const QDateTime &now);

    // The command palette's message results.
    Q_INVOKABLE QVariantList quickSearch(const QString &query) const;
    // Shows a quickSearch row in its folder with its message open.
    Q_INVOKABLE void openResult(const QVariantMap &row);
    // Opens the sender's unsubscribe page, or a composer for an unsubscribe
    // address. Returns an error message, or "".
    Q_INVOKABLE QString unsubscribeCurrent();
    // Picks the link to use from a List-Unsubscribe header: https first.
    static QString unsubscribeLink(const QString &header);

    // Reading
    Q_INVOKABLE void loadRemoteImages();
    // Asks again for the rest of a partial message after a failed download.
    Q_INVOKABLE void retryLoad();
    Q_INVOKABLE void trustSenderImages();
    Q_INVOKABLE void openAttachment(int index);
    Q_INVOKABLE void saveAttachment(int index, const QUrl &destination);
    Q_INVOKABLE static QString sizeLabel(qint64 bytes);

    // AI
    Q_INVOKABLE void primaryAction();
    Q_INVOKABLE void generateReply(const QString &tone);
    Q_INVOKABLE void askAi(const QString &question);

    // Compose. Each returns an error message, or "" on success.
    Q_INVOKABLE QVariantMap replyContext(bool replyAll) const;
    Q_INVOKABLE QVariantMap forwardContext() const;
    // Splits a mailto: link into to/cc/subject/body.
    Q_INVOKABLE static QVariantMap parseMailto(const QString &link);
    Q_INVOKABLE QString sendMail(const QVariantMap &mail);

    // Accounts & settings. Return an error message, or "".
    Q_INVOKABLE QVariantMap accountPreset(const QString &provider) const;
    Q_INVOKABLE QString saveAccount(const QVariantMap &account);
    Q_INVOKABLE QString beginOAuth(const QVariantMap &account);
    Q_INVOKABLE QString removeAccount(const QString &id);
    Q_INVOKABLE QVariantMap loadSettings();
    Q_INVOKABLE QString saveSettings(const QVariantMap &settings);

    // Shared with tests: formats an RFC 3339 date for the thread list.
    static QString dateLabel(const QString &rfc3339, const QDateTime &now);

    void onCoreEvent(const QString &eventJson);

signals:
    void activeFolderChanged();
    void activeAccountChanged();
    void categoryChanged();
    void undoChanged();
    // A message waiting to be sent was taken back: the composer reopens.
    void sendCancelled();
    // Sending started with a delay: the composer can close.
    void sendQueued();
    void accountsChanged();
    void threadsChanged();
    void countsChanged();
    void selectedThreadIndexChanged();
    void currentThreadChanged();
    void searchQueryChanged();
    void aiChanged();
    void aiDrawerOpenChanged();
    void statusMessageChanged();
    void isSyncingChanged();
    void isSendingChanged();
    void sendFinished();
    void sendFailed(const QString &error);
    void oauthFinished(const QString &email);
    void oauthFailed(const QString &error);
    // A desktop notification was clicked, or Gist was launched again: the
    // window should come forward.
    void activateRequested();
    // A mailto: link to open in the composer.
    void mailtoRequested(const QString &link);
    // A reply to the open message, with this text, to open in the composer.
    void replyRequested(bool replyAll, const QString &body);
    // A new message to open in the composer (accountId, to, cc, subject, body).
    void draftRequested(const QVariantMap &draft);

public slots:
    // Called by a second launch of Gist (gist-mail [mailto:link]) on the
    // running one: brings the window forward and opens the link, if any.
    Q_SCRIPTABLE void Open(const QString &link);
    // Called by gist-mcp after it changed mail: show it and push it.
    Q_SCRIPTABLE void Refresh();
    // Called by gist-mcp: opens a draft in the composer for the user to
    // check and send. JSON with reply_to (a message id), reply_all, body;
    // or account_id, to, cc, subject, body for a new message.
    Q_SCRIPTABLE void Draft(const QString &json);

private slots:
    void onNotificationAction(uint id, const QString &action);

private:
    // Runs a core command. On failure returns an invalid QJsonValue and sets *error.
    QJsonValue call(const char *method, const QJsonValue &params = {}, QString *error = nullptr) const;
    void reloadAccounts();
    // keepId selects a conversation by its thread id or by one of its message
    // ids (then that message is opened).
    void reloadThreads(const QString &keepId = {});
    // Loads the selected conversation's messages and picks the one to open.
    void loadConversation(const QString &preferId = {});
    // Ids of the selected conversation that archive and delete act on.
    QStringList actionIds() const;
    QVariantMap selectedRow() const;
    void markConversationRead();
    void reloadCounts();
    void loadCurrentAi();
    void loadDetail(bool allowRemote = false);
    void setStatus(const QString &msg);
    QString currentId() const;
    void moveCurrent(const char *method, const QString &folder, const QString &status);
    void startAi(const QString &task, const QVariantMap &extra = {});
    void notifyNewMail(const QJsonObject &event);
    void offerUndo(const QString &label, int seconds);
    // Selects the conversation holding a message, switching away from an
    // account filter or Inbox side that hides it.
    void revealMessage(const QString &id);
    void clearUndo();
    QHash<QString, QString> accountColors() const;

    GistEngine *m_core = nullptr;
    QString m_activeFolder = "inbox";
    QString m_searchQuery;
    int m_selectedThreadIndex = -1;
    QVariantList m_accounts;
    QVariantList m_threads;
    QVariantList m_conversation; // messages of the selected conversation, oldest first
    QString m_openId;            // the message open in it
    QVariantMap m_detail; // body, html, attachments of the open message
    int m_unread = 0;
    int m_starred = 0;
    int m_snoozed = 0;
    int m_importantUnread = 0;
    int m_otherUnread = 0;
    QString m_activeAccount;
    bool m_splitInbox = true;
    QString m_category = "important";
    QString m_undoLabel;
    bool m_undoIsSend = false; // Undo cancels the pending send
    QStringList m_lastActedIds;  // what the last undoable action moved
    QTimer m_undoTimer;

    bool m_aiBusy = false;
    QString m_aiSummary, m_aiDraft, m_aiAnswer, m_aiError;
    QString m_aiRequestId, m_aiTask, m_aiMessageId;
    int m_aiSeq = 0;
    bool m_aiDrawerOpen = false;

    QString m_statusMessage;
    QSet<QString> m_syncingAccounts;
    bool m_sending = false;
    QString m_notifyMode = "all";
    QHash<uint, QString> m_notifications; // notification id -> message id
};
