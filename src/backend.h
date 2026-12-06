#pragma once

#include <QDateTime>
#include <QJsonObject>
#include <QJsonValue>
#include <QHash>
#include <QSet>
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

public slots:
    // Called by a second launch of Gist (gist-mail [mailto:link]) on the
    // running one: brings the window forward and opens the link, if any.
    Q_SCRIPTABLE void Open(const QString &link);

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
