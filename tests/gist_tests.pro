QT += core gui quick quickcontrols2 testlib dbus network sql
CONFIG += c++17 testcase
TARGET = gist_tests
TEMPLATE = app

INCLUDEPATH += ../src ../core/include
# Link the Rust core statically so the installed binary is self-contained.
LIBS += $$PWD/../core/target/release/libgist_core.a -ldbus-1 -lssl -lcrypto -lpthread -ldl -lm
PRE_TARGETDEPS += $$PWD/../core/target/release/libgist_core.a

HEADERS += ../src/backend.h ../src/theme.h ../src/translator.h
SOURCES += gist_tests.cpp ../src/backend.cpp ../src/theme.cpp ../src/translator.cpp
