QT += core gui qml quick quickcontrols2 dbus network

CONFIG += c++17 release
TARGET = gist-mail
TEMPLATE = app

# Release version (bin/bump-version keeps Cargo.toml and PKGBUILD in step).
VERSION = 0.4.0
DEFINES += GIST_VERSION=\\\"$$VERSION\\\"

INCLUDEPATH += core/include
# Link the Rust core statically so the installed binary is self-contained.
LIBS += $$PWD/core/target/release/libgist_core.a -ldbus-1 -lssl -lcrypto -lpthread -ldl -lm
PRE_TARGETDEPS += $$PWD/core/target/release/libgist_core.a

HEADERS += \
    src/backend.h \
    src/theme.h \
    src/translator.h

SOURCES += \
    src/main.cpp \
    src/backend.cpp \
    src/theme.cpp \
    src/translator.cpp

RESOURCES += src/resources.qrc
