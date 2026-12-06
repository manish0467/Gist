// gist — Native, lightweight, AI-augmented email client for Arch Linux & Omarchy.

#include <QDBusConnection>
#include <QDBusInterface>
#include <QGuiApplication>
#include <QIcon>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QTimer>
#include <QUrl>
#include <cstdio>

#include "backend.h"
#include "theme.h"
#include "translator.h"

int main(int argc, char *argv[]) {
    QGuiApplication app(argc, argv);
    // Keeps the data folder (~/.local/share/gist) from earlier versions.
    app.setApplicationName("gist");
    app.setApplicationVersion(QStringLiteral(GIST_VERSION));

    // Match Wayland app_id and desktop entry icon
    app.setDesktopFileName("gist-mail");
    app.setWindowIcon(QIcon::fromTheme("gist-mail"));

    // gist-mail [mailto:link], as the system mail app is started.
    QString link;
    for (const QString &arg : app.arguments().mid(1))
        if (arg.startsWith("mailto:", Qt::CaseInsensitive))
            link = arg;

    // One Gist per session: two would sync the same mailbox side by side. A
    // second launch hands its link to the running one and exits. A separate
    // GIST_DATA_DIR is a separate profile and runs on its own.
    static const char *service = "io.github.manish0467.GistMail";
    QDBusConnection bus = QDBusConnection::sessionBus();
    const bool single = bus.isConnected() && qEnvironmentVariableIsEmpty("GIST_DATA_DIR");
    if (single && !bus.registerService(service)) {
        QDBusInterface running(service, "/", "io.github.manish0467.GistMail", bus);
        const QDBusMessage reply = running.call("Open", link);
        if (reply.type() == QDBusMessage::ErrorMessage) {
            std::fprintf(stderr, "Gist is already running but did not respond: %s\n", qPrintable(reply.errorMessage()));
            return 1;
        }
        return 0;
    }

    QQuickStyle::setStyle("Material");
    Theme::installFonts();

    Translator translator;
    app.installTranslator(&translator);

    Theme theme;
    Backend backend;
    if (single)
        bus.registerObject("/", &backend, QDBusConnection::ExportScriptableSlots);

    QQmlApplicationEngine engine;
    QObject::connect(&translator, &Translator::changed, &engine, &QQmlEngine::retranslate);
    engine.rootContext()->setContextProperty("translator", &translator);
    engine.rootContext()->setContextProperty("theme", &theme);
    engine.rootContext()->setContextProperty("backend", &backend);

    engine.load(QUrl("qrc:/Main.qml"));
    if (engine.rootObjects().isEmpty())
        return 1;

    // Network work starts once the window is up.
    backend.start();
    if (!link.isEmpty())
        QTimer::singleShot(0, &backend, [&backend, link] { backend.Open(link); });

    return app.exec();
}
