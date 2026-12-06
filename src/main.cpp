// gist — Native, lightweight, AI-augmented email client for Arch Linux & Omarchy.

#include <QGuiApplication>
#include <QIcon>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QUrl>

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

    QQuickStyle::setStyle("Material");
    Theme::installFonts();

    Translator translator;
    app.installTranslator(&translator);

    Theme theme;
    Backend backend;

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

    return app.exec();
}
