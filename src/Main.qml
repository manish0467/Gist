import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Dialogs
import QtQuick.Layouts
import QtCore

ApplicationWindow {
    id: win
    width: 1180
    height: 760
    minimumWidth: 860
    minimumHeight: 540
    visible: true
    title: qsTr("Gist — Fast AI-Augmented Email")
    color: "#121316"

    Material.theme: Material.Dark
    Material.accent: theme.accent
    Material.roundedScale: theme.radius

    // Single-key shortcuts must never fire while the user is typing or a dialog is open.
    readonly property bool typing: activeFocusItem !== null && activeFocusItem.hasOwnProperty("cursorPosition")
    readonly property bool modalOpen: composeDialog.visible || accountDialog.visible || settingsDialog.visible || helpDialog.visible
    readonly property bool keysEnabled: !typing && !modalOpen
    readonly property bool hasThread: backend.currentThread.id !== undefined
    readonly property color dialogColor: "#1d1e23"
    property bool showPlain: false

    function openLink(link) {
        if (link.toLowerCase().startsWith("mailto:")) composeDialog.openMailto(link)
        else Qt.openUrlExternally(link)
    }

    FileDialog {
        id: saveAttachmentDialog
        property int attachmentIndex: -1
        fileMode: FileDialog.SaveFile
        currentFolder: StandardPaths.writableLocation(StandardPaths.DownloadLocation)
        onAccepted: backend.saveAttachment(attachmentIndex, selectedFile)
    }

    Connections {
        target: backend
        function onActivateRequested() { win.raise(); win.requestActivate() }
    }

    Component.onCompleted: if (!backend.hasAccounts) accountDialog.openNew()

    Shortcut { sequence: "?"; enabled: win.keysEnabled; onActivated: helpDialog.open() }
    Shortcut { sequence: "J"; enabled: win.keysEnabled; onActivated: backend.nextThread() }
    Shortcut { sequence: "Down"; enabled: win.keysEnabled; onActivated: backend.nextThread() }
    Shortcut { sequence: "K"; enabled: win.keysEnabled; onActivated: backend.previousThread() }
    Shortcut { sequence: "Up"; enabled: win.keysEnabled; onActivated: backend.previousThread() }
    Shortcut { sequence: "S"; enabled: win.keysEnabled; onActivated: backend.toggleStarCurrent() }
    Shortcut { sequence: "Space"; enabled: win.keysEnabled; onActivated: backend.primaryAction() }
    Shortcut { sequence: "E"; enabled: win.keysEnabled; onActivated: backend.archiveCurrent() }
    Shortcut { sequence: "#"; enabled: win.keysEnabled; onActivated: backend.deleteCurrent() }
    Shortcut { sequence: "Delete"; enabled: win.keysEnabled; onActivated: backend.deleteCurrent() }
    Shortcut { sequence: "U"; enabled: win.keysEnabled; onActivated: backend.toggleReadCurrent() }
    Shortcut { sequence: "I"; enabled: win.keysEnabled; onActivated: backend.moveCurrentToInbox() }
    Shortcut { sequence: "C"; enabled: win.keysEnabled; onActivated: composeDialog.openNew() }
    Shortcut { sequence: "R"; enabled: win.keysEnabled && win.hasThread; onActivated: composeDialog.openReply(false, "") }
    Shortcut { sequence: "A"; enabled: win.keysEnabled && win.hasThread; onActivated: composeDialog.openReply(true, "") }
    Shortcut { sequence: "F"; enabled: win.keysEnabled && win.hasThread; onActivated: composeDialog.openForward() }
    Shortcut { sequence: "V"; enabled: win.keysEnabled && win.hasThread; onActivated: win.showPlain = !win.showPlain }
    Shortcut { sequence: "D"; enabled: win.keysEnabled && win.hasThread; onActivated: backend.generateReply("normal") }
    Shortcut { sequence: "/"; enabled: win.keysEnabled; onActivated: searchInput.forceActiveFocus() }
    Shortcut { sequence: "G,I"; enabled: win.keysEnabled; onActivated: backend.selectFolder("inbox") }
    Shortcut { sequence: "G,S"; enabled: win.keysEnabled; onActivated: backend.selectFolder("starred") }
    Shortcut { sequence: "G,T"; enabled: win.keysEnabled; onActivated: backend.selectFolder("sent") }
    Shortcut { sequence: "G,A"; enabled: win.keysEnabled; onActivated: backend.selectFolder("archive") }
    Shortcut { sequence: "G,D"; enabled: win.keysEnabled; onActivated: backend.selectFolder("trash") }
    Shortcut { sequence: "Ctrl+R"; enabled: !win.modalOpen; onActivated: backend.refresh() }
    Shortcut { sequence: "Ctrl+,"; enabled: !win.modalOpen; onActivated: settingsDialog.open() }
    Shortcut { sequence: "Q"; enabled: win.keysEnabled; onActivated: Qt.quit() }
    Shortcut {
        sequence: "Escape"
        enabled: !win.modalOpen
        onActivated: {
            if (win.typing) threadListView.forceActiveFocus()
            else if (backend.aiDrawerOpen) backend.aiDrawerOpen = false
            else if (backend.searchQuery.length > 0) searchInput.text = ""
        }
    }

    component Kbd: Rectangle {
        property alias text: kbdLabel.text
        implicitWidth: Math.max(18, kbdLabel.implicitWidth + 8); implicitHeight: 18; radius: 3; color: "#2c2e35"
        Text { id: kbdLabel; anchors.centerIn: parent; font.pixelSize: 10; color: "#ffffff" }
    }

    component SectionLabel: Text {
        font.pixelSize: 11; font.bold: true; color: "#8a8f9d"; font.capitalization: Font.AllUppercase
    }

    component ErrorText: Text {
        Layout.fillWidth: true
        visible: text.length > 0
        color: "#ff6b6b"
        font.pixelSize: 12
        wrapMode: Text.Wrap
    }

    Item {
        anchors.fill: parent
        LayoutMirroring.enabled: Qt.application.layoutDirection === Qt.RightToLeft
        LayoutMirroring.childrenInherit: true

        RowLayout {
            anchors.fill: parent
            spacing: 0

            // ---------------------------------------------------------- sidebar
            Rectangle {
                Layout.preferredWidth: 220
                Layout.fillHeight: true
                color: "#17181c"

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 14
                    spacing: 14

                    RowLayout {
                        spacing: 8
                        Rectangle {
                            width: 28; height: 28; radius: 7; color: theme.accent
                            Text { anchors.centerIn: parent; text: "G"; font.bold: true; font.pixelSize: 16; color: theme.accentForeground }
                        }
                        Text { text: "Gist"; font.bold: true; font.pixelSize: 18; color: "#ffffff" }
                        Item { Layout.fillWidth: true }
                        ToolButton {
                            text: "⚙"
                            font.pixelSize: 15
                            ToolTip.visible: hovered
                            ToolTip.text: qsTr("Settings (Ctrl+,)")
                            onClicked: settingsDialog.open()
                        }
                    }

                    Button {
                        Layout.fillWidth: true
                        text: qsTr("＋ Compose")
                        highlighted: true
                        enabled: backend.hasAccounts
                        Material.background: theme.accent
                        Material.foreground: theme.accentForeground
                        onClicked: composeDialog.openNew()
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 4

                        Repeater {
                            model: [
                                { "id": "inbox", "name": qsTr("Inbox"), "icon": "📥", "count": backend.unreadCount },
                                { "id": "starred", "name": qsTr("Starred"), "icon": "⭐", "count": backend.starredCount },
                                { "id": "sent", "name": qsTr("Sent"), "icon": "📤", "count": 0 },
                                { "id": "archive", "name": qsTr("Archive"), "icon": "🗄️", "count": 0 },
                                { "id": "trash", "name": qsTr("Trash"), "icon": "🗑️", "count": 0 }
                            ]

                            delegate: Rectangle {
                                required property var modelData
                                Layout.fillWidth: true
                                height: 36
                                radius: 6
                                color: backend.activeFolder === modelData.id ? Qt.rgba(1, 1, 1, 0.08)
                                       : folderMouse.containsMouse ? Qt.rgba(1, 1, 1, 0.03) : "transparent"

                                RowLayout {
                                    anchors.fill: parent
                                    anchors.leftMargin: 10
                                    anchors.rightMargin: 10
                                    spacing: 10
                                    Text { text: modelData.icon; font.pixelSize: 14 }
                                    Text {
                                        Layout.fillWidth: true
                                        text: modelData.name
                                        font.pixelSize: 13
                                        font.weight: backend.activeFolder === modelData.id ? Font.DemiBold : Font.Normal
                                        color: backend.activeFolder === modelData.id ? "#ffffff" : "#a0a4b0"
                                    }
                                    Rectangle {
                                        visible: modelData.count > 0
                                        width: Math.max(18, countText.contentWidth + 8); height: 18; radius: 9
                                        color: theme.accent
                                        Text {
                                            id: countText
                                            anchors.centerIn: parent
                                            text: modelData.count
                                            font.pixelSize: 11; font.bold: true
                                            color: theme.accentForeground
                                        }
                                    }
                                }
                                MouseArea {
                                    id: folderMouse
                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: backend.selectFolder(modelData.id)
                                }
                            }
                        }
                    }

                    // Accounts
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 6
                        visible: backend.hasAccounts
                        SectionLabel { text: qsTr("Accounts") }
                        Repeater {
                            model: backend.accounts
                            delegate: RowLayout {
                                required property var modelData
                                Layout.fillWidth: true
                                spacing: 8
                                Rectangle { width: 8; height: 8; radius: 4; color: modelData.color || theme.accent }
                                Text {
                                    Layout.fillWidth: true
                                    text: modelData.email
                                    font.pixelSize: 11
                                    color: "#a0a4b0"
                                    elide: Text.ElideRight
                                }
                            }
                        }
                    }

                    Item { Layout.fillHeight: true }

                    Rectangle {
                        Layout.fillWidth: true
                        Layout.preferredHeight: statusText.implicitHeight + 16
                        radius: 6
                        color: Qt.rgba(1, 1, 1, 0.04)
                        border.color: backend.isSyncing ? theme.accent : "transparent"

                        RowLayout {
                            anchors.fill: parent
                            anchors.margins: 8
                            spacing: 8
                            BusyIndicator {
                                running: backend.isSyncing || backend.isSending
                                visible: running
                                Layout.preferredWidth: 16; Layout.preferredHeight: 16
                            }
                            Text {
                                id: statusText
                                Layout.fillWidth: true
                                text: backend.statusMessage || qsTr("Ready")
                                font.pixelSize: 10
                                color: "#8a8f9d"
                                wrapMode: Text.Wrap
                                maximumLineCount: 3
                                elide: Text.ElideRight
                            }
                        }
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        height: 32
                        radius: 6
                        color: Qt.rgba(1, 1, 1, 0.04)
                        RowLayout {
                            anchors.centerIn: parent
                            spacing: 6
                            Text { text: qsTr("Press"); font.pixelSize: 11; color: "#777c88" }
                            Kbd { text: "?" }
                            Text { text: qsTr("for shortcuts"); font.pixelSize: 11; color: "#777c88" }
                        }
                        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: helpDialog.open() }
                    }
                }
            }

            Rectangle { width: 1; Layout.fillHeight: true; color: "#24262c" }

            // ------------------------------------------------------ thread list
            Rectangle {
                Layout.preferredWidth: 340
                Layout.fillHeight: true
                color: "#1a1b20"

                ColumnLayout {
                    anchors.fill: parent
                    spacing: 0

                    Item {
                        Layout.fillWidth: true
                        height: 56
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 12
                            anchors.rightMargin: 12
                            spacing: 8
                            TextField {
                                id: searchInput
                                Layout.fillWidth: true
                                placeholderText: qsTr("Search emails (/)...")
                                font.pixelSize: 13
                                color: "#ffffff"
                                selectByMouse: true
                                background: Rectangle {
                                    radius: 6
                                    color: "#24262d"
                                    border.color: searchInput.activeFocus ? theme.accent : "#2f323c"
                                }
                                onTextChanged: searchDebounce.restart()
                                Keys.onReturnPressed: threadListView.forceActiveFocus()
                                Keys.onDownPressed: threadListView.forceActiveFocus()
                                Timer { id: searchDebounce; interval: 180; onTriggered: backend.searchQuery = searchInput.text }
                            }
                            ToolButton {
                                text: "↻"
                                font.pixelSize: 15
                                enabled: !backend.isSyncing
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Sync now (Ctrl+R)")
                                onClicked: backend.refresh()
                            }
                        }
                    }

                    Rectangle { Layout.fillWidth: true; height: 1; color: "#24262c" }

                    ListView {
                        id: threadListView
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        focus: true
                        model: backend.threads
                        currentIndex: backend.selectedThreadIndex
                        highlightMoveDuration: 0
                        boundsBehavior: Flickable.StopAtBounds
                        reuseItems: true

                        delegate: Rectangle {
                            id: threadDelegate
                            required property var modelData
                            required property int index
                            width: ListView.view.width
                            height: 84
                            color: ListView.isCurrentItem ? Qt.rgba(1, 1, 1, 0.08)
                                   : delegateMouse.containsMouse ? Qt.rgba(1, 1, 1, 0.03) : "transparent"

                            Rectangle {
                                anchors.left: parent.left; anchors.top: parent.top; anchors.bottom: parent.bottom
                                width: 3
                                color: modelData.accountColor || theme.accent
                                opacity: threadDelegate.ListView.isCurrentItem ? 1 : (backend.accounts.length > 1 ? 0.5 : 0)
                            }

                            ColumnLayout {
                                anchors.fill: parent
                                anchors.margins: 10
                                anchors.leftMargin: 14
                                spacing: 3

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 6
                                    Rectangle { width: 8; height: 8; radius: 4; color: theme.accent; visible: modelData.isUnread }
                                    Text {
                                        Layout.fillWidth: true
                                        text: backend.activeFolder === "sent" ? qsTr("To: %1").arg(modelData.to) : modelData.senderName
                                        font.bold: modelData.isUnread
                                        font.pixelSize: 13
                                        color: "#ffffff"
                                        elide: Text.ElideRight
                                    }
                                    Text { text: "📎"; visible: modelData.hasAttachments; font.pixelSize: 11 }
                                    Text { text: "★"; visible: modelData.isStarred; color: theme.accent; font.pixelSize: 11 }
                                    Text { text: modelData.date; font.pixelSize: 11; color: "#7e8391" }
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: modelData.subject
                                    font.bold: modelData.isUnread
                                    font.pixelSize: 12
                                    color: modelData.isUnread ? "#f0f2f5" : "#c4c8d4"
                                    elide: Text.ElideRight
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: modelData.snippet
                                    font.pixelSize: 11
                                    color: "#7e8391"
                                    elide: Text.ElideRight
                                }
                            }

                            MouseArea {
                                id: delegateMouse
                                anchors.fill: parent
                                hoverEnabled: true
                                cursorShape: Qt.PointingHandCursor
                                onClicked: { threadListView.forceActiveFocus(); backend.selectThread(threadDelegate.index) }
                            }
                        }

                        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

                        // Empty states
                        ColumnLayout {
                            anchors.centerIn: parent
                            width: parent.width - 48
                            spacing: 12
                            visible: threadListView.count === 0
                            Text {
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignHCenter
                                wrapMode: Text.Wrap
                                color: "#7e8391"
                                font.pixelSize: 13
                                text: !backend.hasAccounts ? qsTr("Connect an email account to get started.")
                                      : backend.searchQuery.length > 0 ? qsTr("No messages match “%1”.").arg(backend.searchQuery)
                                      : backend.isSyncing ? qsTr("Syncing…")
                                      : qsTr("Nothing here.")
                            }
                            Button {
                                Layout.alignment: Qt.AlignHCenter
                                visible: !backend.hasAccounts
                                text: qsTr("Add account")
                                highlighted: true
                                Material.background: theme.accent
                                Material.foreground: theme.accentForeground
                                onClicked: accountDialog.openNew()
                            }
                        }
                    }
                }
            }

            Rectangle { width: 1; Layout.fillHeight: true; color: "#24262c" }

            // ------------------------------------------------ reading pane + AI
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                color: "#131417"

                ColumnLayout {
                    anchors.fill: parent
                    spacing: 0

                    Rectangle {
                        Layout.fillWidth: true
                        height: 56
                        color: "#18191e"

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 16
                            anchors.rightMargin: 16
                            spacing: 8
                            enabled: win.hasThread

                            Button {
                                text: qsTr("⚡ Gist")
                                highlighted: true
                                Material.background: theme.accent
                                Material.foreground: theme.accentForeground
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Get the gist (Space)")
                                onClicked: backend.primaryAction()
                            }
                            ToolButton {
                                text: "↩"
                                font.pixelSize: 17
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Reply (R)")
                                onClicked: composeDialog.openReply(false, "")
                            }
                            ToolButton {
                                text: "⇇"
                                font.pixelSize: 17
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Reply all (A)")
                                onClicked: composeDialog.openReply(true, "")
                            }
                            ToolButton {
                                text: "↪"
                                font.pixelSize: 17
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Forward (F)")
                                onClicked: composeDialog.openForward()
                            }
                            ToolButton {
                                readonly property bool back: backend.activeFolder === "archive" || backend.activeFolder === "trash"
                                text: back ? "📥" : "🗄️"
                                font.pixelSize: 15
                                ToolTip.visible: hovered
                                ToolTip.text: back ? qsTr("Move to Inbox (I)") : qsTr("Archive (E)")
                                onClicked: back ? backend.moveCurrentToInbox() : backend.archiveCurrent()
                            }
                            ToolButton {
                                text: "🗑️"
                                font.pixelSize: 15
                                ToolTip.visible: hovered
                                ToolTip.text: backend.activeFolder === "trash" ? qsTr("Delete forever (#)") : qsTr("Delete (#)")
                                onClicked: backend.deleteCurrent()
                            }
                            Item { Layout.fillWidth: true }
                            ToolButton {
                                text: backend.currentThread.isUnread ? "●" : "○"
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Toggle read (U)")
                                onClicked: backend.toggleReadCurrent()
                            }
                            ToolButton {
                                text: backend.currentThread.isStarred ? "★" : "☆"
                                font.pixelSize: 16
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Star (S)")
                                onClicked: backend.toggleStarCurrent()
                            }
                            ToolButton {
                                text: backend.aiDrawerOpen ? qsTr("Hide AI") : qsTr("✨ AI")
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("AI assistant (Space)")
                                onClicked: backend.aiDrawerOpen = !backend.aiDrawerOpen
                            }
                        }
                    }

                    Rectangle { Layout.fillWidth: true; height: 1; color: "#24262c" }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        spacing: 0

                        Flickable {
                            id: reader
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            contentWidth: width
                            contentHeight: contentCol.height + 48
                            clip: true
                            boundsBehavior: Flickable.StopAtBounds
                            ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                            Connections {
                                target: backend
                                function onCurrentThreadChanged() { reader.contentY = 0 }
                            }

                            ColumnLayout {
                                id: contentCol
                                width: Math.min(parent.width - 48, 860)
                                anchors.horizontalCenter: parent.horizontalCenter
                                y: 24
                                spacing: 18
                                visible: win.hasThread

                                TextEdit {
                                    Layout.fillWidth: true
                                    text: backend.currentThread.subject || ""
                                    font.pixelSize: 22
                                    font.bold: true
                                    color: "#ffffff"
                                    wrapMode: Text.Wrap
                                    readOnly: true
                                    selectByMouse: true
                                    selectionColor: theme.accent
                                    activeFocusOnPress: false
                                }

                                Rectangle {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: metaCol.implicitHeight + 20
                                    radius: 8
                                    color: "#1b1c22"

                                    RowLayout {
                                        anchors.fill: parent
                                        anchors.margins: 10
                                        spacing: 12
                                        Rectangle {
                                            Layout.alignment: Qt.AlignTop
                                            width: 32; height: 32; radius: 16
                                            color: backend.currentThread.accountColor || theme.accent
                                            Text {
                                                anchors.centerIn: parent
                                                text: (backend.currentThread.senderName || "?").charAt(0).toUpperCase()
                                                font.bold: true; font.pixelSize: 15
                                                color: "#121316"
                                            }
                                        }
                                        ColumnLayout {
                                            id: metaCol
                                            Layout.fillWidth: true
                                            spacing: 2
                                            Text {
                                                text: backend.currentThread.senderName || ""
                                                font.bold: true; font.pixelSize: 13; color: "#ffffff"
                                            }
                                            Text {
                                                text: "<" + (backend.currentThread.senderEmail || "") + ">"
                                                font.pixelSize: 11; color: "#7e8391"
                                            }
                                            Text {
                                                Layout.fillWidth: true
                                                text: qsTr("To: %1").arg(backend.currentThread.to || "")
                                                      + (backend.currentThread.cc ? "   " + qsTr("Cc: %1").arg(backend.currentThread.cc) : "")
                                                font.pixelSize: 11; color: "#7e8391"
                                                elide: Text.ElideRight
                                            }
                                        }
                                        Text {
                                            Layout.alignment: Qt.AlignTop
                                            text: backend.currentThread.dateFull || ""
                                            font.pixelSize: 12; color: "#7e8391"
                                        }
                                    }
                                }

                                // Attachments
                                Flow {
                                    Layout.fillWidth: true
                                    spacing: 8
                                    visible: (backend.currentThread.attachments || []).length > 0
                                    Repeater {
                                        model: backend.currentThread.attachments || []
                                        delegate: Rectangle {
                                            required property var modelData
                                            width: Math.min(260, chipRow.implicitWidth + 16)
                                            height: 36
                                            radius: 8
                                            color: chipMouse.containsMouse ? "#262830" : "#1b1c22"
                                            border.color: "#2f323c"
                                            RowLayout {
                                                id: chipRow
                                                anchors.fill: parent
                                                anchors.leftMargin: 10
                                                anchors.rightMargin: 4
                                                spacing: 6
                                                Text { text: "📎"; font.pixelSize: 12 }
                                                Text {
                                                    Layout.fillWidth: true
                                                    Layout.maximumWidth: 150
                                                    text: modelData.filename
                                                    color: "#ffffff"; font.pixelSize: 12
                                                    elide: Text.ElideMiddle
                                                }
                                                Text { text: modelData.sizeLabel; color: "#7e8391"; font.pixelSize: 11 }
                                                ToolButton {
                                                    text: "⤓"
                                                    implicitWidth: 28; implicitHeight: 28
                                                    z: 2
                                                    ToolTip.visible: hovered
                                                    ToolTip.text: qsTr("Save as…")
                                                    onClicked: {
                                                        saveAttachmentDialog.attachmentIndex = modelData.index
                                                        saveAttachmentDialog.selectedFile = saveAttachmentDialog.currentFolder + "/" + modelData.filename
                                                        saveAttachmentDialog.open()
                                                    }
                                                }
                                            }
                                            MouseArea {
                                                id: chipMouse
                                                anchors.fill: parent
                                                anchors.rightMargin: 32
                                                hoverEnabled: true
                                                cursorShape: Qt.PointingHandCursor
                                                onClicked: backend.openAttachment(modelData.index)
                                                ToolTip.visible: containsMouse
                                                ToolTip.text: qsTr("Open %1").arg(modelData.mime)
                                            }
                                        }
                                    }
                                }

                                // Remote content banner
                                Rectangle {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: bannerRow.implicitHeight + 4
                                    radius: 8
                                    color: "#22242c"
                                    visible: !win.showPlain && backend.currentThread.hasRemote === true && !backend.currentThread.remoteAllowed
                                    RowLayout {
                                        id: bannerRow
                                        anchors.fill: parent
                                        anchors.leftMargin: 12
                                        anchors.rightMargin: 6
                                        Text {
                                            Layout.fillWidth: true
                                            text: qsTr("Remote images are blocked to protect your privacy.")
                                            color: "#a0a4b0"; font.pixelSize: 12
                                            elide: Text.ElideRight
                                        }
                                        Button { flat: true; text: qsTr("Load images"); onClicked: backend.loadRemoteImages() }
                                        Button { flat: true; text: qsTr("Always for this sender"); onClicked: backend.trustSenderImages() }
                                    }
                                }

                                RowLayout {
                                    Layout.fillWidth: true
                                    visible: (backend.currentThread.html || "").length > 0
                                    Item { Layout.fillWidth: true }
                                    Text {
                                        text: win.showPlain ? qsTr("Show formatted (V)") : qsTr("Show plain text (V)")
                                        color: "#7e8391"; font.pixelSize: 11; font.underline: true
                                        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: win.showPlain = !win.showPlain }
                                    }
                                }

                                // HTML mail is shown on light "paper": it is designed for a white background.
                                Rectangle {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: htmlView.implicitHeight + 32
                                    visible: !win.showPlain && (backend.currentThread.html || "").length > 0
                                    radius: 8
                                    color: "#ffffff"
                                    clip: true
                                    TextEdit {
                                        id: htmlView
                                        x: 16; y: 16
                                        width: parent.width - 32
                                        text: parent.visible ? backend.currentThread.html : ""
                                        textFormat: TextEdit.RichText
                                        wrapMode: Text.Wrap
                                        color: "#1f2328"
                                        font.pixelSize: 14
                                        readOnly: true
                                        selectByMouse: true
                                        activeFocusOnPress: false
                                        onLinkActivated: (link) => win.openLink(link)
                                        HoverHandler { cursorShape: htmlView.hoveredLink ? Qt.PointingHandCursor : Qt.IBeamCursor }
                                        ToolTip.visible: hoveredLink.length > 0
                                        ToolTip.text: hoveredLink
                                        ToolTip.delay: 300
                                    }
                                }

                                TextEdit {
                                    Layout.fillWidth: true
                                    visible: win.showPlain || (backend.currentThread.html || "").length === 0
                                    text: backend.currentThread.body || qsTr("(This message has no text content.)")
                                    font.pixelSize: 14
                                    color: "#d8dce6"
                                    wrapMode: Text.Wrap
                                    textFormat: TextEdit.PlainText
                                    readOnly: true
                                    selectByMouse: true
                                    selectionColor: theme.accent
                                    activeFocusOnPress: false
                                }
                            }

                            Text {
                                anchors.centerIn: parent
                                visible: !win.hasThread
                                text: qsTr("No conversation selected")
                                color: "#5d6270"
                                font.pixelSize: 15
                            }
                        }

                        // AI drawer
                        Rectangle {
                            visible: backend.aiDrawerOpen
                            Layout.preferredWidth: 340
                            Layout.fillHeight: true
                            color: "#17181e"
                            border.color: "#24262d"
                            border.width: 1

                            ColumnLayout {
                                anchors.fill: parent
                                anchors.margins: 16
                                spacing: 12

                                RowLayout {
                                    Layout.fillWidth: true
                                    Text { text: "✨ " + qsTr("Gist AI Assistant"); font.bold: true; font.pixelSize: 14; color: "#ffffff" }
                                    Item { Layout.fillWidth: true }
                                    BusyIndicator {
                                        running: backend.isAiBusy; visible: running
                                        Layout.preferredWidth: 20; Layout.preferredHeight: 20
                                    }
                                    ToolButton { text: "✕"; onClicked: backend.aiDrawerOpen = false }
                                }

                                ErrorText { text: backend.aiError }

                                Rectangle {
                                    Layout.fillWidth: true
                                    Layout.preferredHeight: Math.min(220, Math.max(90, summaryText.implicitHeight + 44))
                                    radius: 8
                                    color: "#20222a"
                                    border.color: theme.accent
                                    border.width: 1

                                    ColumnLayout {
                                        anchors.fill: parent
                                        anchors.margins: 12
                                        spacing: 6
                                        RowLayout {
                                            Layout.fillWidth: true
                                            Text { text: qsTr("Summary"); font.bold: true; font.pixelSize: 12; color: theme.accent }
                                            Item { Layout.fillWidth: true }
                                            Text {
                                                text: qsTr("Regenerate")
                                                visible: backend.aiSummary.length > 0 && !backend.isAiBusy
                                                font.pixelSize: 11; color: "#8a8f9d"; font.underline: true
                                                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: backend.primaryAction() }
                                            }
                                        }
                                        ScrollView {
                                            id: summaryScroll
                                            Layout.fillWidth: true
                                            Layout.fillHeight: true
                                            clip: true
                                            TextEdit {
                                                id: summaryText
                                                width: summaryScroll.availableWidth
                                                text: backend.aiSummary || (backend.isAiBusy ? qsTr("Reading…") : qsTr("Press Space to get the gist of this email."))
                                                font.pixelSize: 12
                                                color: "#ffffff"
                                                wrapMode: Text.Wrap
                                                readOnly: true
                                                selectByMouse: true
                                                activeFocusOnPress: false
                                            }
                                        }
                                    }
                                }

                                SectionLabel { text: qsTr("Draft a reply") }
                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 6
                                    Button { Layout.fillWidth: true; text: qsTr("Casual"); enabled: !backend.isAiBusy; onClicked: backend.generateReply("casual") }
                                    Button { Layout.fillWidth: true; text: qsTr("Brief"); enabled: !backend.isAiBusy; onClicked: backend.generateReply("brief") }
                                    Button { Layout.fillWidth: true; text: qsTr("Formal"); enabled: !backend.isAiBusy; onClicked: backend.generateReply("normal") }
                                }

                                ScrollView {
                                    Layout.fillWidth: true
                                    Layout.fillHeight: true
                                    TextArea {
                                        id: draftArea
                                        // Material floats a placeholder over text set from outside; show it only while empty.
                                        placeholderText: text.length > 0 ? "" : qsTr("AI reply drafts appear here. Edit freely, then open in the composer.")
                                        text: backend.aiDraft
                                        font.pixelSize: 12
                                        wrapMode: Text.Wrap
                                        color: "#ffffff"
                                        selectByMouse: true
                                        topInset: 0; bottomInset: 0
                                        padding: 12; topPadding: 12; bottomPadding: 12; leftPadding: 12; rightPadding: 12
                                        background: Rectangle { radius: 6; color: "#20222a" }
                                        onTextChanged: if (activeFocus) backend.aiDraft = text
                                    }
                                }
                                Button {
                                    Layout.fillWidth: true
                                    text: qsTr("Open draft in composer")
                                    enabled: backend.aiDraft.length > 0 && !backend.isAiBusy
                                    onClicked: composeDialog.openReply(false, backend.aiDraft)
                                }

                                SectionLabel { text: qsTr("Ask about this email") }
                                TextField {
                                    id: askField
                                    Layout.fillWidth: true
                                    placeholderText: qsTr("e.g. When is the deadline?")
                                    font.pixelSize: 12
                                    selectByMouse: true
                                    enabled: !backend.isAiBusy
                                    onAccepted: { backend.askAi(text); text = "" }
                                }
                                Text {
                                    Layout.fillWidth: true
                                    visible: backend.aiAnswer.length > 0
                                    text: backend.aiAnswer
                                    font.pixelSize: 12
                                    color: "#d8dce6"
                                    wrapMode: Text.Wrap
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------- compose
    Dialog {
        id: composeDialog
        Material.background: win.dialogColor
        Overlay.modal: Rectangle { color: "#b3000000" }
        background: Rectangle { color: win.dialogColor; radius: 12; border.color: "#2f323c" }
        anchors.centerIn: parent
        width: Math.min(win.width - 80, 760)
        height: Math.min(win.height - 60, 640)
        modal: true
        closePolicy: Popup.NoAutoClose
        title: isForward ? qsTr("Forward") : inReplyTo.length > 0 ? qsTr("Reply") : qsTr("New message")

        property string inReplyTo: ""
        property string references: ""
        property string error: ""
        property bool isForward: false

        ListModel { id: attachmentModel }

        FileDialog {
            id: attachDialog
            fileMode: FileDialog.OpenFiles
            onAccepted: composeDialog.addFiles(selectedFiles)
        }

        DropArea {
            anchors.fill: parent
            z: 10
            onDropped: (drop) => { if (drop.hasUrls) { composeDialog.addFiles(drop.urls); drop.accept() } }
            Rectangle {
                anchors.fill: parent
                visible: parent.containsDrag
                color: Qt.rgba(1, 1, 1, 0.06)
                border.color: theme.accent
                border.width: 2
                radius: 12
                Text { anchors.centerIn: parent; text: qsTr("Drop to attach"); color: theme.accent; font.pixelSize: 16 }
            }
        }

        function addFiles(urls) {
            for (let i = 0; i < urls.length; ++i) {
                const u = urls[i].toString()
                if (!u.startsWith("file:")) continue
                const name = decodeURIComponent(u.substring(u.lastIndexOf("/") + 1))
                attachmentModel.append({ "kind": "file", "url": u, "filename": name, "sizeLabel": "", "messageId": "", "index": -1 })
            }
        }

        function reset() {
            error = ""; inReplyTo = ""; references = ""; isForward = false
            attachmentModel.clear()
            toField.text = ""; ccField.text = ""; bccField.text = ""
            subjectField.text = ""; bodyArea.text = ""
            showCc.checked = false
            fromBox.currentIndex = 0
        }
        function selectAccount(id) {
            for (let i = 0; i < backend.accounts.length; ++i)
                if (backend.accounts[i].id === id) fromBox.currentIndex = i
        }
        function openNew() {
            if (!backend.hasAccounts) { accountDialog.openNew(); return }
            reset()
            open()
            toField.forceActiveFocus()
        }
        function openReply(all, draft) {
            const ctx = backend.replyContext(all)
            if (!ctx.to) return
            reset()
            selectAccount(ctx.accountId)
            toField.text = ctx.to
            ccField.text = ctx.cc
            showCc.checked = ctx.cc.length > 0
            subjectField.text = ctx.subject
            inReplyTo = ctx.inReplyTo
            references = ctx.references
            bodyArea.text = (draft.length > 0 ? draft : "") + "\n\n" + ctx.quote
            open()
            bodyArea.forceActiveFocus()
            bodyArea.cursorPosition = draft.length
        }
        function openForward() {
            const ctx = backend.forwardContext()
            if (!ctx.subject) return
            reset()
            isForward = true
            selectAccount(ctx.accountId)
            subjectField.text = ctx.subject
            bodyArea.text = "\n\n" + ctx.quote
            for (let i = 0; i < ctx.forward.length; ++i) {
                const a = ctx.forward[i]
                attachmentModel.append({ "kind": "forward", "url": "", "filename": a.filename, "sizeLabel": a.sizeLabel,
                                         "messageId": a.messageId, "index": a.index })
            }
            open()
            toField.forceActiveFocus()
        }
        function openMailto(link) {
            if (!backend.hasAccounts) { accountDialog.openNew(); return }
            const m = backend.parseMailto(link)
            reset()
            toField.text = m.to || ""
            ccField.text = m.cc || ""
            bccField.text = m.bcc || ""
            showCc.checked = ccField.text.length > 0 || bccField.text.length > 0
            subjectField.text = m.subject || ""
            bodyArea.text = m.body || ""
            open()
            (toField.text.length > 0 ? subjectField : toField).forceActiveFocus()
        }
        function send() {
            const files = [], forward = []
            for (let i = 0; i < attachmentModel.count; ++i) {
                const a = attachmentModel.get(i)
                if (a.kind === "file") files.push(a.url)
                else forward.push({ "messageId": a.messageId, "index": a.index })
            }
            error = backend.sendMail({
                "files": files, "forward": forward,
                "accountId": backend.accounts[fromBox.currentIndex] ? backend.accounts[fromBox.currentIndex].id : "",
                "to": toField.text, "cc": ccField.text, "bcc": bccField.text,
                "subject": subjectField.text, "body": bodyArea.text,
                "inReplyTo": inReplyTo, "references": references
            })
        }

        Connections {
            target: backend
            function onSendFinished() { if (composeDialog.visible) { composeDialog.reset(); composeDialog.close() } }
            function onSendFailed(err) { composeDialog.error = err }
        }

        Shortcut { sequence: "Ctrl+Return"; enabled: composeDialog.visible && !backend.isSending; onActivated: composeDialog.send() }
        Shortcut { sequence: "Escape"; enabled: composeDialog.visible && !backend.isSending; onActivated: composeDialog.close() }

        ColumnLayout {
            anchors.fill: parent
            spacing: 6

            RowLayout {
                Layout.fillWidth: true
                Label { text: qsTr("From"); Layout.preferredWidth: 60 }
                ComboBox {
                    id: fromBox
                    Layout.fillWidth: true
                    model: backend.accounts
                    textRole: "email"
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Label { text: qsTr("To"); Layout.preferredWidth: 60 }
                TextField { id: toField; Layout.fillWidth: true; selectByMouse: true; placeholderText: qsTr("name@example.com, …") }
                CheckBox { id: showCc; text: qsTr("Cc/Bcc") }
            }
            RowLayout {
                Layout.fillWidth: true
                visible: showCc.checked
                Label { text: qsTr("Cc"); Layout.preferredWidth: 60 }
                TextField { id: ccField; Layout.fillWidth: true; selectByMouse: true }
            }
            RowLayout {
                Layout.fillWidth: true
                visible: showCc.checked
                Label { text: qsTr("Bcc"); Layout.preferredWidth: 60 }
                TextField { id: bccField; Layout.fillWidth: true; selectByMouse: true }
            }
            RowLayout {
                Layout.fillWidth: true
                Label { text: qsTr("Subject"); Layout.preferredWidth: 60 }
                TextField { id: subjectField; Layout.fillWidth: true; selectByMouse: true }
            }
            ScrollView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                TextArea {
                    id: bodyArea
                    wrapMode: Text.Wrap
                    font.pixelSize: 13
                    selectByMouse: true
                    background: Rectangle { radius: 6; color: "#1b1c22" }
                }
            }
            Flow {
                Layout.fillWidth: true
                spacing: 6
                visible: attachmentModel.count > 0
                Repeater {
                    model: attachmentModel
                    delegate: Rectangle {
                        required property int index
                        required property string filename
                        required property string sizeLabel
                        height: 30
                        width: Math.min(240, attRow.implicitWidth + 12)
                        radius: 6
                        color: "#24262d"
                        RowLayout {
                            id: attRow
                            anchors.fill: parent
                            anchors.leftMargin: 8
                            spacing: 4
                            Text { text: "📎"; font.pixelSize: 11 }
                            Text { Layout.maximumWidth: 150; text: filename; color: "#ffffff"; font.pixelSize: 12; elide: Text.ElideMiddle }
                            Text { text: sizeLabel; visible: sizeLabel.length > 0; color: "#7e8391"; font.pixelSize: 11 }
                            ToolButton {
                                text: "✕"
                                implicitWidth: 26; implicitHeight: 26
                                onClicked: attachmentModel.remove(index)
                            }
                        }
                    }
                }
            }
            ErrorText { text: composeDialog.error }
            RowLayout {
                Layout.fillWidth: true
                Button {
                    text: qsTr("📎 Attach")
                    flat: true
                    enabled: !backend.isSending
                    onClicked: attachDialog.open()
                }
                Text { text: qsTr("Ctrl+Enter to send · Esc to close · drop files to attach"); color: "#7e8391"; font.pixelSize: 11 }
                Item { Layout.fillWidth: true }
                BusyIndicator { running: backend.isSending; visible: running; Layout.preferredWidth: 24; Layout.preferredHeight: 24 }
                Button { text: qsTr("Discard"); enabled: !backend.isSending; onClicked: { composeDialog.reset(); composeDialog.close() } }
                Button {
                    text: backend.isSending ? qsTr("Sending…") : qsTr("Send")
                    enabled: !backend.isSending
                    highlighted: true
                    Material.background: theme.accent
                    Material.foreground: theme.accentForeground
                    onClicked: composeDialog.send()
                }
            }
        }
    }

    // -------------------------------------------------------------- account
    Dialog {
        id: accountDialog
        Material.background: win.dialogColor
        Overlay.modal: Rectangle { color: "#b3000000" }
        background: Rectangle { color: win.dialogColor; radius: 12; border.color: "#2f323c" }
        anchors.centerIn: parent
        width: 480
        modal: true
        closePolicy: Popup.CloseOnEscape
        title: accountId.length > 0 ? qsTr("Edit account") : qsTr("Add an email account")

        property string accountId: ""
        property string error: ""
        property bool waiting: false
        readonly property var presetKeys: ["gmail", "microsoft", "fastmail", "icloud", "yahoo", "other"]
        readonly property var preset: backend.accountPreset(presetKeys[providerBox.currentIndex])
        readonly property bool canOAuth: preset.oauth !== undefined
        readonly property bool useOAuth: canOAuth && authBox.currentIndex === 0
        readonly property bool showServers: presetKeys[providerBox.currentIndex] === "other" || advanced.checked

        function applyPreset() {
            imapHost.text = preset.imapHost; imapPort.text = preset.imapPort
            smtpHost.text = preset.smtpHost; smtpPort.text = preset.smtpPort
        }
        function openNew() {
            accountId = ""; error = ""; waiting = false
            nameField.text = ""; emailField.text = ""; userField.text = ""; passField.text = ""
            advanced.checked = false
            providerBox.currentIndex = 0
            authBox.currentIndex = 0
            applyPreset()
            open()
        }
        function openEdit(acc) {
            accountId = acc.id; error = ""; waiting = false
            nameField.text = acc.name; emailField.text = acc.email; userField.text = acc.username; passField.text = ""
            providerBox.currentIndex = acc.auth === "oauth_google" ? 0 : acc.auth === "oauth_microsoft" ? 1 : 5
            authBox.currentIndex = acc.auth === "password" ? 1 : 0
            imapHost.text = acc.imapHost; imapPort.text = acc.imapPort
            smtpHost.text = acc.smtpHost; smtpPort.text = acc.smtpPort
            advanced.checked = true
            open()
        }
        function payload() {
            return {
                "id": accountId, "name": nameField.text, "email": emailField.text,
                "username": userField.text, "password": passField.text,
                "imapHost": imapHost.text, "imapPort": parseInt(imapPort.text) || 993,
                "smtpHost": smtpHost.text, "smtpPort": parseInt(smtpPort.text) || 465,
                "auth": useOAuth ? preset.oauth : "password"
            }
        }
        function submit() {
            if (useOAuth) {
                error = backend.beginOAuth(payload())
                waiting = error.length === 0
            } else {
                error = backend.saveAccount(payload())
                if (error.length === 0) close()
            }
        }

        Connections {
            target: backend
            function onOauthFinished(email) { if (accountDialog.waiting) { accountDialog.waiting = false; accountDialog.close() } }
            function onOauthFailed(err) { if (accountDialog.waiting) { accountDialog.waiting = false; accountDialog.error = err } }
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 8

            ComboBox {
                id: providerBox
                Layout.fillWidth: true
                model: ["Gmail", "Outlook / Microsoft 365", "Fastmail", "iCloud", "Yahoo", qsTr("Other (IMAP/SMTP)")]
                onActivated: accountDialog.applyPreset()
            }
            ComboBox {
                id: authBox
                Layout.fillWidth: true
                visible: accountDialog.canOAuth
                model: [providerBox.currentIndex === 0 ? qsTr("Sign in with Google") : qsTr("Sign in with Microsoft"),
                        qsTr("App password")]
            }
            TextField { id: emailField; Layout.fillWidth: true; placeholderText: qsTr("Email address"); selectByMouse: true; inputMethodHints: Qt.ImhEmailCharactersOnly }
            TextField { id: nameField; Layout.fillWidth: true; placeholderText: qsTr("Your name (shown to recipients)"); selectByMouse: true }
            TextField {
                id: passField
                Layout.fillWidth: true
                visible: !accountDialog.useOAuth
                placeholderText: accountDialog.accountId.length > 0 ? qsTr("Password (leave empty to keep the saved one)") : qsTr("Password or app password")
                echoMode: TextInput.Password
                selectByMouse: true
                onAccepted: accountDialog.submit()
            }
            Text {
                Layout.fillWidth: true
                visible: !accountDialog.useOAuth && providerBox.currentIndex <= 4
                wrapMode: Text.Wrap
                font.pixelSize: 11
                color: "#8a8f9d"
                text: qsTr("Most providers require an app password for IMAP when two-factor sign-in is on. Gist keeps it in your system keyring, not on disk.")
            }
            CheckBox { id: advanced; text: qsTr("Server settings"); visible: providerBox.currentIndex !== 5 }
            GridLayout {
                Layout.fillWidth: true
                visible: accountDialog.showServers
                columns: 2
                TextField { id: imapHost; Layout.fillWidth: true; placeholderText: qsTr("IMAP server"); selectByMouse: true }
                TextField { id: imapPort; Layout.preferredWidth: 80; placeholderText: "993"; validator: IntValidator { bottom: 1; top: 65535 } }
                TextField { id: smtpHost; Layout.fillWidth: true; placeholderText: qsTr("SMTP server"); selectByMouse: true }
                TextField { id: smtpPort; Layout.preferredWidth: 80; placeholderText: "465"; validator: IntValidator { bottom: 1; top: 65535 } }
                TextField { id: userField; Layout.fillWidth: true; Layout.columnSpan: 2; placeholderText: qsTr("Username (defaults to the email address)"); selectByMouse: true }
            }
            Text {
                Layout.fillWidth: true
                visible: accountDialog.waiting
                wrapMode: Text.Wrap
                color: theme.accent
                text: qsTr("Finish signing in in your browser. This window closes when it's done.")
            }
            ErrorText { text: accountDialog.error }
            RowLayout {
                Layout.fillWidth: true
                Item { Layout.fillWidth: true }
                Button { text: qsTr("Cancel"); onClicked: accountDialog.close() }
                Button {
                    text: accountDialog.useOAuth ? qsTr("Sign in in browser") : qsTr("Save")
                    enabled: !accountDialog.waiting && emailField.text.length > 0
                    highlighted: true
                    Material.background: theme.accent
                    Material.foreground: theme.accentForeground
                    onClicked: accountDialog.submit()
                }
            }
        }
    }

    // ------------------------------------------------------------- settings
    Dialog {
        id: settingsDialog
        Material.background: win.dialogColor
        Overlay.modal: Rectangle { color: "#b3000000" }
        background: Rectangle { color: win.dialogColor; radius: 12; border.color: "#2f323c" }
        anchors.centerIn: parent
        width: Math.min(win.width - 80, 560)
        height: Math.min(win.height - 60, 560)
        modal: true
        title: qsTr("Settings")
        property var s: ({})
        property string error: ""
        property string saved: ""
        readonly property var providers: ["ollama", "anthropic", "openai", "gemini"]
        readonly property string provider: providers[providerSel.currentIndex] || "ollama"

        onAboutToShow: {
            s = backend.loadSettings()
            error = ""; saved = ""
            providerSel.currentIndex = Math.max(0, providers.indexOf(s.ai_provider))
            loadProviderFields()
            notifySel.currentIndex = Math.max(0, ["all", "important", "off"].indexOf(s.notify_mode))
            signatureField.text = s.signature_name || ""
            googleId.text = s.google_client_id || ""
            googleSecret.text = ""
            msId.text = s.microsoft_client_id || ""
        }
        function loadProviderFields() {
            modelField.text = s.ai_models ? s.ai_models[provider] : ""
            urlField.text = s.ai_base_urls ? s.ai_base_urls[provider] : ""
            keyField.text = ""
        }
        function save() {
            const out = {
                "ai.provider": provider,
                ["ai." + provider + ".model"]: modelField.text,
                "notify.mode": ["all", "important", "off"][notifySel.currentIndex],
                "signature.name": signatureField.text,
                "oauth.google.client_id": googleId.text,
                "oauth.microsoft.client_id": msId.text
            }
            if (provider === "ollama" || provider === "openai") out["ai." + provider + ".base_url"] = urlField.text
            if (keyField.text.length > 0) out["ai_key." + provider] = keyField.text
            if (googleSecret.text.length > 0) out["oauth.google.client_secret"] = googleSecret.text
            error = backend.saveSettings(out)
            if (error.length === 0) { s = backend.loadSettings(); keyField.text = ""; saved = qsTr("Saved.") }
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 8
            TabBar {
                id: tabs
                Layout.fillWidth: true
                TabButton { text: qsTr("Accounts") }
                TabButton { text: qsTr("AI") }
                TabButton { text: qsTr("General") }
                TabButton { text: qsTr("Sign-in") }
            }
            StackLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                currentIndex: tabs.currentIndex

                // Accounts
                ColumnLayout {
                    spacing: 8
                    Repeater {
                        model: backend.accounts
                        delegate: RowLayout {
                            required property var modelData
                            Layout.fillWidth: true
                            Rectangle { width: 10; height: 10; radius: 5; color: modelData.color || theme.accent }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0
                                Text { text: modelData.email; color: "#ffffff"; font.pixelSize: 13 }
                                Text {
                                    text: modelData.imapHost + " · " + (modelData.auth === "password" ? qsTr("password in keyring") : qsTr("OAuth"))
                                    color: "#7e8391"; font.pixelSize: 11
                                }
                            }
                            Button { text: qsTr("Edit"); flat: true; onClicked: { settingsDialog.close(); accountDialog.openEdit(modelData) } }
                            Button {
                                text: qsTr("Remove")
                                flat: true
                                onClicked: confirmRemove.ask(modelData)
                            }
                        }
                    }
                    Button { text: qsTr("＋ Add account"); onClicked: { settingsDialog.close(); accountDialog.openNew() } }
                    Item { Layout.fillHeight: true }
                }

                // AI
                ColumnLayout {
                    spacing: 8
                    ComboBox {
                        id: providerSel
                        Layout.fillWidth: true
                        model: [qsTr("Ollama (local, private)"), "Anthropic Claude", qsTr("OpenAI or compatible"), "Google Gemini"]
                        onActivated: settingsDialog.loadProviderFields()
                    }
                    TextField { id: modelField; Layout.fillWidth: true; placeholderText: qsTr("Model"); selectByMouse: true }
                    TextField {
                        id: urlField
                        Layout.fillWidth: true
                        visible: settingsDialog.provider === "ollama" || settingsDialog.provider === "openai"
                        placeholderText: qsTr("Server URL")
                        selectByMouse: true
                    }
                    TextField {
                        id: keyField
                        Layout.fillWidth: true
                        visible: settingsDialog.provider !== "ollama"
                        echoMode: TextInput.Password
                        selectByMouse: true
                        placeholderText: settingsDialog.s.ai_has_key && settingsDialog.s.ai_has_key[settingsDialog.provider]
                                         ? qsTr("API key saved in keyring (type to replace)") : qsTr("API key")
                    }
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        font.pixelSize: 11
                        color: "#8a8f9d"
                        text: settingsDialog.provider === "ollama"
                              ? qsTr("Runs on your machine: install Ollama, then run `ollama pull %1`. Nothing leaves your computer.").arg(modelField.text || "llama3.2")
                              : qsTr("The open email is sent to this provider when you ask for a summary, draft or answer.")
                    }
                    Item { Layout.fillHeight: true }
                }

                // General
                ColumnLayout {
                    spacing: 8
                    Label { text: qsTr("Desktop notifications for new mail") }
                    ComboBox {
                        id: notifySel
                        Layout.fillWidth: true
                        model: [qsTr("All new mail"), qsTr("Important only (high priority, starred, people you've written to)"), qsTr("Off")]
                    }
                    Label { text: qsTr("Name used to sign AI drafts") }
                    TextField { id: signatureField; Layout.fillWidth: true; placeholderText: qsTr("Defaults to the account name"); selectByMouse: true }
                    Item { Layout.fillHeight: true }
                }

                // Sign-in (OAuth client registration)
                ColumnLayout {
                    spacing: 8
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        font.pixelSize: 11
                        color: "#8a8f9d"
                        text: qsTr("Browser sign-in needs an OAuth client of type “Desktop app”, registered in Google Cloud Console or Microsoft Entra. See README → OAuth setup.")
                    }
                    TextField { id: googleId; Layout.fillWidth: true; placeholderText: qsTr("Google client ID"); selectByMouse: true }
                    TextField {
                        id: googleSecret
                        Layout.fillWidth: true
                        echoMode: TextInput.Password
                        placeholderText: settingsDialog.s.google_client_secret_set ? qsTr("Google client secret (saved; type to replace)") : qsTr("Google client secret")
                        selectByMouse: true
                    }
                    TextField { id: msId; Layout.fillWidth: true; placeholderText: qsTr("Microsoft application (client) ID"); selectByMouse: true }
                    Item { Layout.fillHeight: true }
                }
            }
            ErrorText { text: settingsDialog.error }
            RowLayout {
                Layout.fillWidth: true
                Text { text: settingsDialog.saved; color: theme.accent; font.pixelSize: 12 }
                Item { Layout.fillWidth: true }
                Button { text: qsTr("Close"); onClicked: settingsDialog.close() }
                Button {
                    text: qsTr("Save")
                    visible: tabs.currentIndex > 0
                    highlighted: true
                    Material.background: theme.accent
                    Material.foreground: theme.accentForeground
                    onClicked: settingsDialog.save()
                }
            }
        }
    }

    Dialog {
        id: confirmRemove
        Material.background: win.dialogColor
        Overlay.modal: Rectangle { color: "#b3000000" }
        background: Rectangle { color: win.dialogColor; radius: 12; border.color: "#2f323c" }
        anchors.centerIn: parent
        modal: true
        title: qsTr("Remove account?")
        property var account: ({})
        function ask(acc) { account = acc; open() }
        standardButtons: Dialog.Cancel | Dialog.Ok
        Text {
            width: 360
            wrapMode: Text.Wrap
            color: "#ffffff"
            text: qsTr("Gist will forget %1 and delete its downloaded mail and saved password from this computer. Mail on the server is not touched.").arg(confirmRemove.account.email || "")
        }
        onAccepted: settingsDialog.error = backend.removeAccount(account.id)
    }

    // ------------------------------------------------------------ shortcuts
    Dialog {
        id: helpDialog
        Material.background: win.dialogColor
        Overlay.modal: Rectangle { color: "#b3000000" }
        background: Rectangle { color: win.dialogColor; radius: 12; border.color: "#2f323c" }
        anchors.centerIn: parent
        width: 520
        modal: true
        title: qsTr("Keyboard shortcuts")
        standardButtons: Dialog.Close

        GridLayout {
            anchors.fill: parent
            columns: 2
            columnSpacing: 12
            rowSpacing: 6

            Repeater {
                model: [
                    { "key": "J / K", "desc": qsTr("Next / previous message") },
                    { "key": "Space", "desc": qsTr("Get the gist (AI summary)") },
                    { "key": "R / A", "desc": qsTr("Reply / reply all") },
                    { "key": "F", "desc": qsTr("Forward (with attachments)") },
                    { "key": "V", "desc": qsTr("Switch formatted / plain text") },
                    { "key": "D", "desc": qsTr("Draft a reply with AI") },
                    { "key": "C", "desc": qsTr("Compose") },
                    { "key": "E", "desc": qsTr("Archive") },
                    { "key": "# / Del", "desc": qsTr("Delete (in Trash: delete forever)") },
                    { "key": "I", "desc": qsTr("Move back to Inbox") },
                    { "key": "S", "desc": qsTr("Star / unstar") },
                    { "key": "U", "desc": qsTr("Mark read / unread") },
                    { "key": "G then I/S/T/A/D", "desc": qsTr("Go to Inbox / Starred / Sent / Archive / Trash") },
                    { "key": "/", "desc": qsTr("Search") },
                    { "key": "Esc", "desc": qsTr("Leave a text field / close AI / clear search") },
                    { "key": "Ctrl+R", "desc": qsTr("Sync now") },
                    { "key": "Ctrl+,", "desc": qsTr("Settings") },
                    { "key": "Ctrl+Enter", "desc": qsTr("Send (in composer)") },
                    { "key": "Q", "desc": qsTr("Quit") }
                ]
                delegate: Item {
                    required property var modelData
                    Layout.columnSpan: 2
                    Layout.fillWidth: true
                    implicitHeight: 24
                    RowLayout {
                        anchors.fill: parent
                        spacing: 12
                        Rectangle {
                            Layout.preferredWidth: 120
                            height: 22
                            radius: 4
                            color: "#2a2d37"
                            Text { anchors.centerIn: parent; text: modelData.key; font.bold: true; font.pixelSize: 11; color: theme.accent }
                        }
                        Text { Layout.fillWidth: true; text: modelData.desc; font.pixelSize: 12; color: "#ffffff" }
                    }
                }
            }
        }
    }
}
