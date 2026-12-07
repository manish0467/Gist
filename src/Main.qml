import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Dialogs
import QtQuick.Layouts
import QtQuick.Shapes
import QtQuick.Templates as T
import QtCore

ApplicationWindow {
    id: win
    width: 1180
    height: 760
    minimumWidth: 860
    minimumHeight: 540
    visible: true
    title: qsTr("Gist")
    color: canvas

    // ------------------------------------------------------------- palette
    // Every colour comes from the Omarchy theme (theme/colors.toml), so Gist
    // looks like it shipped with whatever theme is active, light or dark.
    function mix(a, b, t) {
        return Qt.rgba(a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, 1)
    }
    readonly property color canvas: theme.colors.background
    readonly property color rail: theme.colors.dark_background
    readonly property color sunk: theme.colors.darker_background
    readonly property color raised: theme.colors.lighter_background
    readonly property color ink: theme.colors.foreground
    readonly property color strong: theme.colors.bright_foreground
    readonly property color selected: theme.colors.selection
    readonly property color danger: theme.colors.red
    // Derived tones keep the same contrast on every theme.
    readonly property color dim: mix(ink, canvas, 0.34)
    readonly property color faint: mix(ink, canvas, 0.52)
    readonly property color line: mix(ink, canvas, 0.86)
    readonly property color hover: mix(ink, canvas, 0.94)
    readonly property color well: theme.light ? canvas : sunk   // text inputs
    readonly property int corner: theme.radius
    readonly property int smallCorner: Math.min(theme.radius, 5)

    Material.theme: theme.light ? Material.Light : Material.Dark
    Material.accent: theme.accent
    Material.primary: theme.accent
    Material.background: canvas
    Material.foreground: ink
    Material.roundedScale: theme.radius

    // Single-key shortcuts must never fire while the user is typing or a dialog is open.
    readonly property bool typing: activeFocusItem !== null && activeFocusItem.hasOwnProperty("cursorPosition")
    readonly property bool modalOpen: composeDialog.visible || accountDialog.visible || settingsDialog.visible || helpDialog.visible
                                      || palette.visible || snoozeMenu.visible
    readonly property bool keysEnabled: !typing && !modalOpen
    readonly property bool hasThread: backend.currentThread.id !== undefined
    // A message synced as a preview: replies and forwards wait for the full text.
    readonly property bool partial: hasThread && backend.currentThread.partial === true
    readonly property bool complete: hasThread && !partial
    readonly property bool inArchiveOrTrash: backend.activeFolder === "archive" || backend.activeFolder === "trash"
    property bool showPlain: false

    // The open conversation around the message being read. Long ones show
    // the first and last earlier message until "N more" is clicked.
    readonly property int openIndex: {
        const c = backend.conversation
        for (let i = 0; i < c.length; ++i)
            if (c[i].id === backend.currentThread.id) return i
        return -1
    }
    readonly property var earlier: openIndex > 0 ? backend.conversation.slice(0, openIndex) : []
    readonly property var later: openIndex >= 0 ? backend.conversation.slice(openIndex + 1) : []
    property bool showAllEarlier: false
    readonly property bool foldEarlier: !showAllEarlier && earlier.length > 3

    function openLink(link) {
        if (link.toLowerCase().startsWith("mailto:")) composeDialog.openMailto(link)
        else Qt.openUrlExternally(link)
    }

    // A steady colour per sender for the initials avatar, in the theme's tone.
    function avatarColor(key) {
        // FNV-1a: addresses share endings (".com"), so every letter must count.
        let h = 0x811c9dc5
        for (let i = 0; i < key.length; ++i) h = Math.imul(h ^ key.charCodeAt(i), 0x01000193) >>> 0
        return Qt.hsla((h % 360) / 360, theme.light ? 0.42 : 0.34, theme.light ? 0.52 : 0.40, 1)
    }

    function escapeHtml(text) {
        return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
    }

    // The status line's hints run the same actions as their keys.
    function runKey(key) {
        switch (key) {
        case "Space": backend.primaryAction(); break
        case "R": composeDialog.openReply(false, ""); break
        case "A": composeDialog.openReply(true, ""); break
        case "F": composeDialog.openForward(); break
        case "E": backend.archiveCurrent(); break
        case "I": backend.moveCurrentToInbox(); break
        case "#": backend.deleteCurrent(); break
        case "U": backend.toggleReadCurrent(); break
        case "H": snoozeMenu.openMenu(); break
        case "Z": backend.undo(); break
        case "?": helpDialog.open(); break
        case "Ctrl+K": palette.openPalette(); break
        }
    }

    // 24-unit line icons, drawn rather than borrowed from an emoji font.
    readonly property var icons: ({
        "inbox": "M3.5 13.5h4.75l1.5 2.5h4.5l1.5-2.5h4.75 M3.5 13.5 6 5.5h12l2.5 8v5h-17z",
        "starred": "M12 3.8l2.5 5.1 5.6.8-4.05 3.95.95 5.6L12 16.6l-5 2.65.95-5.6L3.9 9.7l5.6-.8z",
        "sent": "M20.5 3.5 3.5 10.5l7 3 3 7z M10.5 13.5l10-10",
        "archive": "M3.5 4.5h17v4h-17z M5 8.5v11h14v-11 M10 12.5h4",
        "trash": "M4 6.5h16 M9.5 6.5V4h5v2.5 M6 6.5l1 13.5h10l1-13.5 M10 10.5v6 M14 10.5v6",
        "compose": "M4 20h3.5L19 8.5 15.5 5 4 16.5z M13 7.5l3.5 3.5",
        "settings": "M4 7h9 M17 7h3 M4 17h3 M11 17h9 M15 5v4 M9 15v4",
        "search": "M10.5 16.5a6 6 0 1 0 0-12 6 6 0 0 0 0 12z M15 15l5 5",
        "clip": "M15.5 7 8.6 13.9a1.8 1.8 0 0 0 2.55 2.55l7.1-7.1a3.6 3.6 0 0 0-5.1-5.1L6 11.4a5.4 5.4 0 0 0 7.65 7.65L19.5 13",
        "save": "M12 4v11 M7.5 10.5 12 15l4.5-4.5 M5 19.5h14",
        "close": "M6 6l12 12 M18 6 6 18",
        "snoozed": "M12 20.5a8 8 0 1 0 0-16 8 8 0 0 0 0 16z M12 8.5v4l2.5 1.5 M5 3.5 3 5.5 M19 3.5l2 2",
        "shield": "M12 3.5l7 2.5v5.5c0 4.4-3 7.6-7 9-4-1.4-7-4.6-7-9V6z M9 12l2 2 4-4",
        "undo": "M8.5 13.5 4 9l4.5-4.5 M4 9h10a5.5 5.5 0 0 1 0 11h-3",
        "mail": "M3.5 6h17v12h-17z M3.5 6.5 12 13l8.5-6.5"
    })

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
        function onMailtoRequested(link) { composeDialog.openMailto(link) }
        // From an AI app, through gist-mcp: drafts open here to be checked.
        function onReplyRequested(all, body) { composeDialog.openReply(all, body) }
        function onDraftRequested(d) { composeDialog.openDraft(d) }
        function onSelectedThreadIndexChanged() { win.showAllEarlier = false }
    }

    Component.onCompleted: if (!backend.hasAccounts) accountDialog.openNew()

    Shortcut { sequence: "?"; enabled: win.keysEnabled; onActivated: helpDialog.open() }
    Shortcut { sequence: "J"; enabled: win.keysEnabled; onActivated: backend.nextThread() }
    Shortcut { sequence: "Down"; enabled: win.keysEnabled; onActivated: backend.nextThread() }
    Shortcut { sequence: "K"; enabled: win.keysEnabled; onActivated: backend.previousThread() }
    Shortcut { sequence: "Up"; enabled: win.keysEnabled; onActivated: backend.previousThread() }
    Shortcut { sequence: "N"; enabled: win.keysEnabled; onActivated: backend.stepMessage(1) }
    Shortcut { sequence: "P"; enabled: win.keysEnabled; onActivated: backend.stepMessage(-1) }
    Shortcut { sequence: "S"; enabled: win.keysEnabled; onActivated: backend.toggleStarCurrent() }
    Shortcut { sequence: "Space"; enabled: win.keysEnabled; onActivated: backend.primaryAction() }
    Shortcut { sequence: "E"; enabled: win.keysEnabled; onActivated: backend.archiveCurrent() }
    Shortcut { sequence: "#"; enabled: win.keysEnabled; onActivated: backend.deleteCurrent() }
    Shortcut { sequence: "Delete"; enabled: win.keysEnabled; onActivated: backend.deleteCurrent() }
    Shortcut { sequence: "U"; enabled: win.keysEnabled; onActivated: backend.toggleReadCurrent() }
    Shortcut { sequence: "I"; enabled: win.keysEnabled; onActivated: backend.moveCurrentToInbox() }
    Shortcut { sequence: "C"; enabled: win.keysEnabled; onActivated: composeDialog.openNew() }
    Shortcut { sequence: "R"; enabled: win.keysEnabled && win.complete; onActivated: composeDialog.openReply(false, "") }
    Shortcut { sequence: "A"; enabled: win.keysEnabled && win.complete; onActivated: composeDialog.openReply(true, "") }
    Shortcut { sequence: "F"; enabled: win.keysEnabled && win.complete; onActivated: composeDialog.openForward() }
    Shortcut { sequence: "V"; enabled: win.keysEnabled && win.hasThread; onActivated: win.showPlain = !win.showPlain }
    Shortcut { sequence: "D"; enabled: win.keysEnabled && win.complete; onActivated: backend.generateReply("normal") }
    Shortcut { sequence: "/"; enabled: win.keysEnabled; onActivated: searchInput.forceActiveFocus() }
    Shortcut { sequence: "H"; enabled: win.keysEnabled && win.hasThread; onActivated: snoozeMenu.openMenu() }
    Shortcut { sequence: "Z"; enabled: win.keysEnabled; onActivated: backend.undo() }
    Shortcut { sequence: "Ctrl+Z"; enabled: win.keysEnabled; onActivated: backend.undo() }
    Shortcut {
        sequence: "Ctrl+K"
        enabled: !win.modalOpen || palette.visible
        onActivated: palette.visible ? palette.close() : palette.openPalette()
    }
    // Ctrl+1…9 shows one account, Ctrl+0 all of them.
    Instantiator {
        model: 9
        delegate: Shortcut {
            required property int index
            sequence: "Ctrl+" + (index + 1)
            enabled: !win.modalOpen && index < backend.accounts.length && backend.accounts.length > 1
            onActivated: backend.selectAccountAt(index)
        }
    }
    Shortcut { sequence: "Ctrl+0"; enabled: !win.modalOpen; onActivated: backend.selectAccountAt(-1) }
    Shortcut { sequence: "G,I"; enabled: win.keysEnabled; onActivated: { backend.selectFolder("inbox"); backend.setCategory("important") } }
    Shortcut { sequence: "G,O"; enabled: win.keysEnabled; onActivated: { backend.selectFolder("inbox"); backend.setCategory("other") } }
    Shortcut { sequence: "G,Z"; enabled: win.keysEnabled; onActivated: backend.selectFolder("snoozed") }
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

    // ---------------------------------------------------------- components
    component Glyph: Shape {
        id: glyph
        property string d
        property color tint: win.dim
        property color fill: "transparent"
        property real size: 16
        implicitWidth: size
        implicitHeight: size
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeColor: glyph.tint
            fillColor: glyph.fill
            strokeWidth: 1.5
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            scale: Qt.size(glyph.size / 24, glyph.size / 24)
            PathSvg { path: glyph.d }
        }
    }

    component Kbd: Rectangle {
        property alias text: kbdLabel.text
        implicitWidth: Math.max(18, kbdLabel.implicitWidth + 10)
        implicitHeight: 18
        radius: win.smallCorner
        color: win.raised
        border.color: win.line
        Text {
            id: kbdLabel
            anchors.centerIn: parent
            font.family: "IBM Plex Mono"
            font.pixelSize: 11
            color: win.ink
        }
    }

    component IconButton: T.AbstractButton {
        id: iconButton
        property string d
        property string tip
        property real size: 16
        property color tint: hovered ? win.strong : win.dim
        property color fill: "transparent"
        implicitWidth: 28
        implicitHeight: 28
        background: Rectangle {
            radius: win.smallCorner
            color: iconButton.hovered || iconButton.down ? win.hover : "transparent"
            border.color: iconButton.visualFocus ? theme.accent : "transparent"
        }
        contentItem: Item {
            Glyph { anchors.centerIn: parent; d: iconButton.d; size: iconButton.size; tint: iconButton.tint; fill: iconButton.fill }
        }
        ToolTip.visible: hovered && tip.length > 0
        ToolTip.text: tip
        ToolTip.delay: 400
    }

    // A folded message of the open conversation: who, when, its first line.
    component ConversationRow: T.AbstractButton {
        id: convRow
        required property var message
        Layout.fillWidth: true
        implicitWidth: implicitContentWidth + leftPadding + rightPadding
        implicitHeight: implicitContentHeight + topPadding + bottomPadding
        leftPadding: 10
        rightPadding: 10
        topPadding: 9
        bottomPadding: 9
        onClicked: backend.openMessage(message.id)
        background: Rectangle {
            radius: win.smallCorner
            color: convRow.hovered || convRow.down ? win.hover : "transparent"
            border.color: convRow.visualFocus ? theme.accent : "transparent"
        }
        contentItem: ColumnLayout {
            spacing: 2
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Rectangle {
                    visible: convRow.message.isUnread === true
                    width: 6; height: 6; radius: 3
                    color: theme.accent
                }
                Text {
                    Layout.fillWidth: true
                    text: convRow.message.folder === "sent" ? qsTr("You") : convRow.message.senderName
                    font.weight: convRow.message.isUnread ? Font.DemiBold : Font.Medium
                    color: win.strong
                    elide: Text.ElideRight
                }
                Glyph { visible: convRow.message.hasAttachments === true; d: win.icons.clip; size: 13; tint: win.faint }
                Text {
                    // Messages of one conversation are often on the same day.
                    text: convRow.message.dateFull
                    font.pixelSize: 12
                    font.features: { "tnum": 1 }
                    color: win.faint
                }
            }
            Text {
                Layout.fillWidth: true
                text: convRow.message.snippet
                font.pixelSize: 13
                color: win.dim
                elide: Text.ElideRight
            }
        }
    }

    // A quiet text button: the default for secondary actions.
    component Link: T.AbstractButton {
        id: link
        property color tint: win.dim
        implicitWidth: linkLabel.implicitWidth + 14
        implicitHeight: 26
        opacity: enabled ? 1 : 0.45
        contentItem: Text {
            id: linkLabel
            text: link.text
            font.pixelSize: 12
            color: link.hovered ? win.strong : link.tint
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }
        background: Rectangle {
            radius: win.smallCorner
            color: link.hovered || link.down ? win.hover : "transparent"
            border.color: link.visualFocus ? theme.accent : "transparent"
        }
    }

    // Buttons in dialogs: highlighted is the one primary action, flat has no outline.
    component Btn: T.Button {
        id: btn
        implicitWidth: Math.max(72, btnLabel.implicitWidth + 28)
        implicitHeight: 34
        opacity: enabled ? 1 : 0.5
        contentItem: Text {
            id: btnLabel
            text: btn.text
            font.pixelSize: 13
            font.weight: btn.highlighted ? Font.DemiBold : Font.Medium
            color: btn.highlighted ? theme.accentForeground : btn.hovered ? win.strong : win.ink
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }
        background: Rectangle {
            radius: win.smallCorner
            color: btn.highlighted ? (btn.down ? Qt.darker(theme.accent, 1.12) : theme.accent)
                 : btn.hovered || btn.down ? win.hover : "transparent"
            border.width: btn.visualFocus ? 2 : 1
            border.color: btn.visualFocus ? (btn.highlighted ? win.strong : theme.accent)
                        : btn.highlighted || btn.flat ? "transparent" : win.line
        }
    }

    component Field: T.TextField {
        id: field
        implicitWidth: 200
        implicitHeight: 34
        leftPadding: 10
        rightPadding: 10
        font.pixelSize: 13
        color: win.strong
        selectionColor: win.selected
        selectedTextColor: win.strong
        placeholderTextColor: win.faint
        selectByMouse: true
        verticalAlignment: TextInput.AlignVCenter
        Text {
            x: field.leftPadding
            width: field.width - field.leftPadding - field.rightPadding
            height: field.height
            verticalAlignment: Text.AlignVCenter
            visible: field.text.length === 0 && field.preeditText.length === 0
            text: field.placeholderText
            color: field.placeholderTextColor
            font: field.font
            elide: Text.ElideRight
        }
        background: Rectangle {
            radius: win.smallCorner
            color: win.well
            border.color: field.activeFocus ? theme.accent : win.line
        }
    }

    component Area: T.TextArea {
        id: area
        padding: 12
        font.pixelSize: 13
        color: win.strong
        selectionColor: win.selected
        selectedTextColor: win.strong
        wrapMode: Text.Wrap
        selectByMouse: true
        Text {
            x: area.leftPadding
            y: area.topPadding
            width: area.width - area.leftPadding - area.rightPadding
            visible: area.text.length === 0 && area.preeditText.length === 0
            text: area.placeholderText
            color: win.faint
            font: area.font
            wrapMode: Text.Wrap
        }
        background: Rectangle {
            radius: win.smallCorner
            color: win.well
            border.color: area.activeFocus ? theme.accent : win.line
        }
    }

    component Sheet: Dialog {
        id: sheet
        anchors.centerIn: parent
        modal: true
        padding: 20
        topPadding: 4
        Material.background: win.canvas
        Overlay.modal: Rectangle { color: Qt.rgba(0, 0, 0, theme.light ? 0.25 : 0.55) }
        background: Rectangle { color: win.canvas; radius: win.corner; border.color: win.line }
        header: Text {
            text: sheet.title
            leftPadding: 20
            topPadding: 18
            bottomPadding: 10
            font.pixelSize: 16
            font.weight: Font.DemiBold
            color: win.strong
        }
    }

    // Material's combo box, sized to sit in a row of Fields.
    component Choice: ComboBox {
        implicitHeight: 36
        topInset: 0
        bottomInset: 0
        font.pixelSize: 13
        Material.containerStyle: Material.Outlined
    }

    component ErrorText: Text {
        Layout.fillWidth: true
        visible: text.length > 0
        color: win.danger
        font.pixelSize: 12
        wrapMode: Text.Wrap
    }

    component Rule: Rectangle {
        Layout.fillWidth: true
        implicitHeight: 1
        color: win.line
    }

    // ---------------------------------------------------------------- layout
    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        LayoutMirroring.enabled: Qt.application.layoutDirection === Qt.RightToLeft
        LayoutMirroring.childrenInherit: true

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            // ---------------------------------------------------------- sidebar
            Rectangle {
                // Narrower in small windows, so the reading pane keeps room.
                Layout.preferredWidth: win.width < 1000 ? 176 : 204
                Layout.fillHeight: true
                color: win.rail

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 12
                    anchors.topMargin: 10
                    spacing: 0

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: 8
                        Text {
                            Layout.fillWidth: true
                            text: "Gist"
                            font.pixelSize: 17
                            font.weight: Font.DemiBold
                            font.letterSpacing: -0.2
                            color: win.strong
                        }
                        IconButton { d: win.icons.settings; tip: qsTr("Settings (Ctrl+,)"); onClicked: settingsDialog.open() }
                    }

                    T.AbstractButton {
                        id: composeButton
                        Layout.fillWidth: true
                        Layout.topMargin: 14
                        implicitHeight: 34
                        enabled: backend.hasAccounts
                        opacity: enabled ? 1 : 0.5
                        onClicked: composeDialog.openNew()
                        background: Rectangle {
                            radius: win.smallCorner
                            color: composeButton.hovered ? win.hover : "transparent"
                            border.color: composeButton.visualFocus ? theme.accent : win.line
                        }
                        contentItem: RowLayout {
                            spacing: 10
                            Item { implicitWidth: 0 }
                            Glyph { d: win.icons.compose; tint: theme.accent }
                            Text { Layout.fillWidth: true; text: qsTr("New message"); color: win.strong; font.weight: Font.Medium }
                            Kbd { text: "C" }
                            Item { implicitWidth: 0 }
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 14
                        spacing: 1

                        Repeater {
                            model: [
                                { "id": "inbox", "name": qsTr("Inbox"),
                                  "count": backend.splitInbox ? backend.importantUnread : backend.unreadCount },
                                { "id": "starred", "name": qsTr("Starred"), "count": backend.starredCount },
                                // Only there while something is snoozed.
                                { "id": "snoozed", "name": qsTr("Snoozed"), "count": backend.snoozedCount,
                                  "hide": backend.snoozedCount === 0 && backend.activeFolder !== "snoozed" },
                                { "id": "sent", "name": qsTr("Sent"), "count": 0 },
                                { "id": "archive", "name": qsTr("Archive"), "count": 0 },
                                { "id": "trash", "name": qsTr("Trash"), "count": 0 }
                            ]

                            delegate: T.AbstractButton {
                                id: folderButton
                                required property var modelData
                                readonly property bool active: backend.activeFolder === modelData.id
                                Layout.fillWidth: true
                                visible: !modelData.hide
                                implicitHeight: 32
                                onClicked: backend.selectFolder(modelData.id)
                                background: Rectangle {
                                    radius: win.smallCorner
                                    color: folderButton.active ? win.selected : folderButton.hovered ? win.hover : "transparent"
                                    border.color: folderButton.visualFocus ? theme.accent : "transparent"
                                }
                                contentItem: RowLayout {
                                    spacing: 10
                                    Item { implicitWidth: 0 }
                                    Glyph { d: win.icons[folderButton.modelData.id]; tint: folderButton.active ? theme.accent : win.dim }
                                    Text {
                                        Layout.fillWidth: true
                                        text: folderButton.modelData.name
                                        font.weight: folderButton.active ? Font.DemiBold : Font.Normal
                                        color: folderButton.active ? win.strong : win.ink
                                    }
                                    Text {
                                        visible: folderButton.modelData.count > 0
                                        text: folderButton.modelData.count
                                        font.pixelSize: 12
                                        font.weight: Font.DemiBold
                                        font.features: { "tnum": 1 }
                                        color: folderButton.modelData.id === "inbox" ? theme.accent : win.dim
                                    }
                                    Item { implicitWidth: 0 }
                                }
                            }
                        }
                    }

                    Item { Layout.fillHeight: true }

                    // Accounts, coloured as their messages are in the list. With
                    // more than one, each can be shown on its own (Ctrl+1…9).
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 1
                        visible: backend.hasAccounts
                        Text {
                            Layout.leftMargin: 8
                            Layout.bottomMargin: 4
                            visible: backend.accounts.length > 1
                            text: qsTr("Accounts")
                            font.pixelSize: 11
                            font.weight: Font.Medium
                            font.letterSpacing: 0.4
                            color: win.faint
                        }
                        Repeater {
                            model: backend.accounts.length > 1
                                   ? [{ "id": "", "email": qsTr("All accounts"), "color": "", "unread": 0, "key": "Ctrl+0" }].concat(backend.accounts)
                                   : backend.accounts
                            delegate: T.AbstractButton {
                                id: accountButton
                                required property var modelData
                                required property int index
                                readonly property bool several: backend.accounts.length > 1
                                readonly property bool active: several && backend.activeAccount === modelData.id
                                Layout.fillWidth: true
                                implicitHeight: several ? 28 : 22
                                enabled: several
                                onClicked: backend.selectAccount(modelData.id)
                                ToolTip.visible: hovered && several
                                ToolTip.text: modelData.key || ("Ctrl+" + index)
                                ToolTip.delay: 600
                                background: Rectangle {
                                    radius: win.smallCorner
                                    color: accountButton.active ? win.selected : accountButton.hovered ? win.hover : "transparent"
                                }
                                contentItem: RowLayout {
                                    spacing: 8
                                    Item { implicitWidth: 0 }
                                    Rectangle {
                                        width: 6; height: 6; radius: 3
                                        color: accountButton.modelData.id === "" ? "transparent" : accountButton.modelData.color || theme.accent
                                        border.color: accountButton.modelData.id === "" ? win.dim : "transparent"
                                    }
                                    Text {
                                        Layout.fillWidth: true
                                        text: accountButton.modelData.email
                                        font.pixelSize: 12
                                        font.weight: accountButton.active ? Font.DemiBold : Font.Normal
                                        color: accountButton.active ? win.strong : win.dim
                                        elide: Text.ElideRight
                                    }
                                    Text {
                                        visible: accountButton.several && (accountButton.modelData.unread || 0) > 0
                                        text: accountButton.modelData.unread || ""
                                        font.pixelSize: 11
                                        font.features: { "tnum": 1 }
                                        color: win.faint
                                    }
                                    Item { implicitWidth: 0 }
                                }
                            }
                        }
                    }
                }
            }

            Rectangle { width: 1; Layout.fillHeight: true; color: win.line }

            // ------------------------------------------------------ thread list
            Rectangle {
                Layout.preferredWidth: Math.round(Math.max(260, Math.min(360, win.width * 0.27)))
                Layout.fillHeight: true
                color: win.rail

                ColumnLayout {
                    anchors.fill: parent
                    spacing: 0

                    Field {
                        id: searchInput
                        Layout.fillWidth: true
                        Layout.margins: 10
                        leftPadding: 32
                        placeholderText: qsTr("Search mail")
                        onTextChanged: searchDebounce.restart()
                        Keys.onReturnPressed: threadListView.forceActiveFocus()
                        Keys.onDownPressed: threadListView.forceActiveFocus()
                        Timer { id: searchDebounce; interval: 180; onTriggered: backend.searchQuery = searchInput.text }
                        Glyph { x: 10; anchors.verticalCenter: parent.verticalCenter; d: win.icons.search; size: 15; tint: win.faint }
                        Kbd {
                            anchors.right: parent.right
                            anchors.rightMargin: 8
                            anchors.verticalCenter: parent.verticalCenter
                            visible: !searchInput.activeFocus && searchInput.text.length === 0
                            text: "/"
                        }
                    }

                    // The Inbox, split: mail from people, and the rest.
                    RowLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: 10
                        Layout.rightMargin: 10
                        Layout.bottomMargin: 6
                        visible: backend.categoryShown
                        spacing: 4
                        Repeater {
                            model: [
                                { "id": "important", "name": qsTr("Important"), "count": backend.importantUnread, "key": "G I" },
                                { "id": "other", "name": qsTr("Other"), "count": backend.otherUnread, "key": "G O" }
                            ]
                            delegate: T.AbstractButton {
                                id: tab
                                required property var modelData
                                readonly property bool active: backend.category === modelData.id
                                implicitHeight: 28
                                implicitWidth: tabRow.implicitWidth + 20
                                focusPolicy: Qt.NoFocus
                                onClicked: backend.setCategory(modelData.id)
                                ToolTip.visible: hovered
                                ToolTip.text: modelData.key
                                ToolTip.delay: 600
                                background: Rectangle {
                                    radius: win.smallCorner
                                    color: tab.active ? win.selected : tab.hovered ? win.hover : "transparent"
                                }
                                contentItem: Item {
                                    Row {
                                        id: tabRow
                                        anchors.centerIn: parent
                                        spacing: 6
                                        Text {
                                            text: tab.modelData.name
                                            font.weight: tab.active ? Font.DemiBold : Font.Medium
                                            color: tab.active ? win.strong : win.dim
                                        }
                                        Text {
                                            visible: tab.modelData.count > 0
                                            text: tab.modelData.count
                                            font.pixelSize: 12
                                            font.features: { "tnum": 1 }
                                            color: tab.active ? theme.accent : win.faint
                                        }
                                    }
                                }
                            }
                        }
                        Item { Layout.fillWidth: true }
                    }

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
                            readonly property bool current: ListView.isCurrentItem
                            readonly property bool unread: modelData.isUnread
                            width: ListView.view.width
                            height: 76
                            color: current ? win.selected : delegateMouse.containsMouse ? win.hover : "transparent"

                            // With several accounts, the left edge says which one a message came to.
                            Rectangle {
                                visible: backend.accounts.length > 1
                                width: 2
                                height: parent.height
                                color: threadDelegate.modelData.accountColor || theme.accent
                            }
                            Rectangle {
                                visible: threadDelegate.unread
                                x: 7; y: 24
                                width: 6; height: 6; radius: 3
                                color: theme.accent
                            }
                            // Who it is from, at a glance.
                            Rectangle {
                                x: 18; y: 12
                                width: 30; height: 30; radius: 15
                                readonly property string who: backend.activeFolder === "sent" ? threadDelegate.modelData.to
                                                                                               : threadDelegate.modelData.senderEmail
                                color: win.avatarColor((who || "").toLowerCase())
                                Text {
                                    anchors.centerIn: parent
                                    text: backend.activeFolder === "sent" ? (parent.who || "?").charAt(0).toUpperCase()
                                                                          : threadDelegate.modelData.initials || "?"
                                    font.pixelSize: 11
                                    font.weight: Font.DemiBold
                                    color: "#ffffff"
                                }
                            }

                            ColumnLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 58
                                anchors.rightMargin: 14
                                anchors.topMargin: 10
                                anchors.bottomMargin: 10
                                spacing: 2

                                RowLayout {
                                    Layout.fillWidth: true
                                    spacing: 6
                                    Text {
                                        Layout.fillWidth: true
                                        // The message count of a conversation follows the name, quieter.
                                        text: win.escapeHtml(backend.activeFolder === "sent" ? qsTr("To: %1").arg(threadDelegate.modelData.to) : threadDelegate.modelData.senderName)
                                              + (threadDelegate.modelData.count > 1 ? "&nbsp;&nbsp;<font color=\"" + win.faint + "\">" + threadDelegate.modelData.count + "</font>" : "")
                                        textFormat: Text.StyledText
                                        font.weight: threadDelegate.unread ? Font.DemiBold : Font.Medium
                                        color: win.strong
                                        elide: Text.ElideRight
                                    }
                                    Glyph { visible: threadDelegate.modelData.hasAttachments; d: win.icons.clip; size: 13; tint: win.faint }
                                    Glyph { visible: threadDelegate.modelData.isStarred; d: win.icons.starred; size: 13; tint: theme.accent; fill: theme.accent }
                                    // Snoozed mail shows when it comes back instead.
                                    Glyph {
                                        visible: (threadDelegate.modelData.snoozedLabel || "").length > 0
                                        d: win.icons.snoozed; size: 13; tint: theme.accent
                                    }
                                    Text {
                                        text: threadDelegate.modelData.snoozedLabel || threadDelegate.modelData.date
                                        font.pixelSize: 12
                                        font.features: { "tnum": 1 }
                                        color: (threadDelegate.modelData.snoozedLabel || "").length > 0 ? theme.accent
                                             : threadDelegate.unread ? win.ink : win.faint
                                    }
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: threadDelegate.modelData.subject
                                    font.weight: threadDelegate.unread ? Font.DemiBold : Font.Normal
                                    color: threadDelegate.unread ? win.strong : win.ink
                                    elide: Text.ElideRight
                                }
                                Text {
                                    Layout.fillWidth: true
                                    text: threadDelegate.modelData.snippet
                                    font.pixelSize: 12
                                    color: win.dim
                                    elide: Text.ElideRight
                                }
                            }

                            MouseArea {
                                id: delegateMouse
                                anchors.fill: parent
                                hoverEnabled: true
                                onClicked: { threadListView.forceActiveFocus(); backend.selectThread(threadDelegate.index) }
                            }
                        }

                        ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }

                        // Empty states
                        ColumnLayout {
                            anchors.centerIn: parent
                            width: parent.width - 48
                            spacing: 14
                            visible: threadListView.count === 0
                            Text {
                                Layout.fillWidth: true
                                horizontalAlignment: Text.AlignHCenter
                                wrapMode: Text.Wrap
                                color: win.dim
                                text: !backend.hasAccounts ? qsTr("Connect an email account to get started.")
                                      : backend.searchQuery.length > 0 ? qsTr("No messages match “%1”.").arg(backend.searchQuery)
                                      : backend.activeFolder === "snoozed" ? qsTr("Nothing snoozed. Press H on a conversation to bring it back later.")
                                      : backend.categoryShown && backend.category === "important" && !backend.isSyncing
                                        ? qsTr("Nothing from people right now. Newsletters and notifications are in Other.")
                                      : backend.isSyncing ? qsTr("Syncing…")
                                      : qsTr("Nothing here.")
                            }
                            Btn {
                                Layout.alignment: Qt.AlignHCenter
                                visible: !backend.hasAccounts
                                text: qsTr("Add account")
                                highlighted: true
                                onClicked: accountDialog.openNew()
                            }
                        }
                    }
                }
            }

            Rectangle { width: 1; Layout.fillHeight: true; color: win.line }

            // ------------------------------------------------------ reading pane
            Flickable {
                id: reader
                Layout.fillWidth: true
                Layout.fillHeight: true
                contentWidth: width
                contentHeight: contentCol.height + 72
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                Connections {
                    target: backend
                    function onCurrentThreadChanged() { reader.contentY = 0 }
                }

                ColumnLayout {
                    id: contentCol
                    // A reading measure of about 75 characters, set from the left like a letter.
                    x: Math.max(28, Math.min(56, (reader.width - width) / 2))
                    y: 36
                    width: Math.min(reader.width - 56, 600)
                    spacing: 0
                    visible: win.hasThread

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 12
                        TextEdit {
                            Layout.fillWidth: true
                            // A conversation is headed by the subject it started with.
                            text: (backend.conversation.length > 1 ? backend.conversation[0].subject
                                                                   : backend.currentThread.subject) || ""
                            font.pixelSize: 24
                            font.weight: Font.DemiBold
                            font.letterSpacing: -0.3
                            color: win.strong
                            wrapMode: Text.Wrap
                            readOnly: true
                            selectByMouse: true
                            selectionColor: win.selected
                            selectedTextColor: win.strong
                            activeFocusOnPress: false
                        }
                        IconButton {
                            Layout.alignment: Qt.AlignTop
                            d: win.icons.snoozed
                            size: 18
                            visible: backend.currentThread.folder === "inbox"
                            tint: (backend.currentThread.snoozedUntil || 0) > 0 ? theme.accent : hovered ? win.strong : win.faint
                            tip: qsTr("Snooze (H)")
                            onClicked: snoozeMenu.openMenu()
                        }
                        IconButton {
                            Layout.alignment: Qt.AlignTop
                            readonly property bool on: backend.currentThread.isStarred === true
                            d: win.icons.starred
                            size: 18
                            tint: on ? theme.accent : hovered ? win.strong : win.faint
                            fill: on ? theme.accent : "transparent"
                            tip: on ? qsTr("Unstar (S)") : qsTr("Star (S)")
                            onClicked: backend.toggleStarCurrent()
                        }
                    }

                    // Earlier messages of the conversation, folded.
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 14
                        Layout.leftMargin: -10
                        Layout.rightMargin: -10
                        spacing: 0
                        visible: win.earlier.length > 0
                        Repeater {
                            model: win.foldEarlier ? win.earlier.slice(0, 1) : win.earlier
                            delegate: ConversationRow { required property var modelData; message: modelData }
                        }
                        Link {
                            Layout.leftMargin: 4
                            visible: win.foldEarlier
                            text: win.earlier.length - 2 === 1 ? qsTr("1 more message")
                                                                : qsTr("%1 more messages").arg(win.earlier.length - 2)
                            onClicked: win.showAllEarlier = true
                        }
                        Repeater {
                            model: win.foldEarlier ? win.earlier.slice(-1) : []
                            delegate: ConversationRow { required property var modelData; message: modelData }
                        }
                    }
                    Rectangle {
                        Layout.fillWidth: true
                        Layout.topMargin: 6
                        visible: win.earlier.length > 0
                        height: 1
                        color: win.line
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 14
                        spacing: 8
                        Text {
                            text: backend.currentThread.folder === "sent" && win.earlier.length + win.later.length > 0
                                  ? qsTr("You") : backend.currentThread.senderName || ""
                            font.pixelSize: 14
                            font.weight: Font.DemiBold
                            color: win.strong
                        }
                        Text {
                            Layout.fillWidth: true
                            text: backend.currentThread.senderEmail || ""
                            color: win.dim
                            elide: Text.ElideRight
                        }
                        Text {
                            text: backend.currentThread.dateFull || ""
                            font.pixelSize: 12
                            font.features: { "tnum": 1 }
                            color: win.dim
                        }
                    }
                    Text {
                        Layout.fillWidth: true
                        Layout.topMargin: 3
                        text: qsTr("To %1").arg(backend.currentThread.to || "")
                              + (backend.currentThread.cc ? "    " + qsTr("Cc %1").arg(backend.currentThread.cc) : "")
                        font.pixelSize: 12
                        color: win.dim
                        elide: Text.ElideRight
                    }

                    // Privacy: open trackers are always blocked; say so, and
                    // offer the sender's own way out of a mailing list.
                    RowLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 10
                        spacing: 6
                        readonly property var trackers: backend.currentThread.trackers || []
                        visible: backend.currentThread.trackers !== undefined
                        Glyph { d: win.icons.shield; size: 14; tint: parent.trackers.length > 0 ? theme.accent : win.faint }
                        Text {
                            Layout.fillWidth: true
                            text: parent.trackers.length === 0 ? qsTr("No trackers found")
                                  : parent.trackers.length === 1 ? qsTr("Blocked a tracker from %1").arg(parent.trackers[0])
                                  : qsTr("Blocked %1 trackers: %2").arg(parent.trackers.length).arg(parent.trackers.join(", "))
                            font.pixelSize: 12
                            color: win.dim
                            elide: Text.ElideRight
                        }
                        Link {
                            visible: (backend.currentThread.listUnsubscribe || "").length > 0
                            text: qsTr("Unsubscribe")
                            onClicked: backend.unsubscribeCurrent()
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 6
                        spacing: 6
                        visible: (backend.currentThread.snoozedUntil || 0) > 0
                        Glyph { d: win.icons.snoozed; size: 14; tint: theme.accent }
                        Text {
                            Layout.fillWidth: true
                            text: qsTr("Snoozed until %1").arg(backend.currentThread.snoozedLabel || "")
                            font.pixelSize: 12
                            color: win.dim
                        }
                        Link { text: qsTr("Unsnooze"); tint: theme.accent; onClicked: backend.unsnoozeCurrent() }
                    }

                    // Attachments
                    Flow {
                        Layout.fillWidth: true
                        Layout.topMargin: 16
                        spacing: 8
                        visible: (backend.currentThread.attachments || []).length > 0
                        Repeater {
                            model: backend.currentThread.attachments || []
                            delegate: Rectangle {
                                required property var modelData
                                width: Math.min(320, chipRow.implicitWidth + 14)
                                height: 34
                                radius: win.smallCorner
                                color: chipMouse.containsMouse ? win.hover : "transparent"
                                border.color: win.line
                                RowLayout {
                                    id: chipRow
                                    anchors.fill: parent
                                    anchors.leftMargin: 10
                                    anchors.rightMargin: 3
                                    spacing: 7
                                    Glyph { d: win.icons.clip; size: 14 }
                                    Text {
                                        Layout.fillWidth: true
                                        Layout.maximumWidth: 200
                                        text: modelData.filename
                                        color: win.strong
                                        elide: Text.ElideMiddle
                                    }
                                    Text { text: modelData.sizeLabel; color: win.faint; font.pixelSize: 12 }
                                    IconButton {
                                        d: win.icons.save
                                        size: 15
                                        z: 2
                                        tip: qsTr("Save as…")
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
                                    ToolTip.delay: 400
                                }
                            }
                        }
                    }

                    // ------------------------------------------------ the gist
                    // Space puts the short version above the letter, where it is read first.
                    Item {
                        id: gistBlock
                        Layout.fillWidth: true
                        Layout.topMargin: 26
                        visible: backend.aiDrawerOpen
                        implicitHeight: gistCol.implicitHeight

                        Rectangle { width: 2; height: parent.height; color: theme.accent }

                        ColumnLayout {
                            id: gistCol
                            x: 20
                            width: parent.width - 20
                            spacing: 10

                            RowLayout {
                                Layout.fillWidth: true
                                spacing: 10
                                Text { text: qsTr("The gist"); font.pixelSize: 12; font.weight: Font.DemiBold; color: theme.accent }
                                Text {
                                    visible: backend.isAiBusy
                                    text: qsTr("Reading…")
                                    font.pixelSize: 12
                                    color: win.dim
                                    SequentialAnimation on opacity {
                                        running: backend.isAiBusy
                                        loops: Animation.Infinite
                                        NumberAnimation { from: 1; to: 0.35; duration: 700 }
                                        NumberAnimation { from: 0.35; to: 1; duration: 700 }
                                    }
                                }
                                Item { Layout.fillWidth: true }
                                Link {
                                    text: qsTr("Summarise again")
                                    visible: backend.aiSummary.length > 0 && !backend.isAiBusy
                                    onClicked: backend.primaryAction()
                                }
                                IconButton { d: win.icons.close; size: 14; tip: qsTr("Close (Esc)"); onClicked: backend.aiDrawerOpen = false }
                            }

                            ErrorText { text: backend.aiError }

                            // One line per point, with a hanging dash; prose summaries stay a paragraph.
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 4
                                Repeater {
                                    model: backend.aiSummary.split("\n").filter(l => l.trim().length > 0)
                                    delegate: Text {
                                        required property string modelData
                                        readonly property bool point: /^\s*([-*•]|\d+[.)])\s+/.test(modelData)
                                        Layout.fillWidth: true
                                        leftPadding: point ? 18 : 0
                                        text: modelData.replace(/^\s*([-*•]|\d+[.)])\s+/, "")
                                        textFormat: Text.PlainText
                                        font.pixelSize: 15
                                        lineHeight: 1.3
                                        color: win.strong
                                        wrapMode: Text.Wrap
                                        Text { visible: parent.point; text: "–"; font.pixelSize: 15; color: theme.accent }
                                    }
                                }
                            }
                            Text {
                                Layout.fillWidth: true
                                visible: backend.aiSummary.length === 0 && !backend.isAiBusy && backend.aiError.length === 0
                                text: qsTr("Press Space to get the gist of this email.")
                                font.pixelSize: 15
                                color: win.dim
                                wrapMode: Text.Wrap
                            }

                            RowLayout {
                                Layout.fillWidth: true
                                Layout.topMargin: 4
                                spacing: 2
                                Text { text: qsTr("Draft a reply"); font.pixelSize: 12; color: win.faint; rightPadding: 6 }
                                Link { text: qsTr("Casual"); enabled: !backend.isAiBusy && win.complete; onClicked: backend.generateReply("casual") }
                                Link { text: qsTr("Brief"); enabled: !backend.isAiBusy && win.complete; onClicked: backend.generateReply("brief") }
                                Link { text: qsTr("Formal"); enabled: !backend.isAiBusy && win.complete; onClicked: backend.generateReply("normal") }
                            }

                            Area {
                                id: draftArea
                                Layout.fillWidth: true
                                Layout.preferredHeight: Math.min(260, Math.max(96, implicitHeight))
                                visible: backend.aiDraft.length > 0
                                text: backend.aiDraft
                                onTextChanged: if (activeFocus) backend.aiDraft = text
                            }
                            Btn {
                                visible: backend.aiDraft.length > 0
                                enabled: !backend.isAiBusy
                                text: qsTr("Edit in composer")
                                onClicked: composeDialog.openReply(false, backend.aiDraft)
                            }

                            Field {
                                id: askField
                                Layout.fillWidth: true
                                placeholderText: qsTr("Ask about this email, like “When is the deadline?”")
                                enabled: !backend.isAiBusy
                                onAccepted: { backend.askAi(text); text = "" }
                            }
                            Text {
                                Layout.fillWidth: true
                                visible: backend.aiAnswer.length > 0
                                text: backend.aiAnswer
                                font.pixelSize: 14
                                color: win.ink
                                wrapMode: Text.Wrap
                            }
                        }
                    }

                    Rule { Layout.topMargin: 26 }

                    // A message synced as a preview: the rest is on its way.
                    RowLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 14
                        spacing: 4
                        visible: win.partial
                        readonly property string error: backend.currentThread.loadError || ""
                        Text {
                            id: loadNotice
                            Layout.fillWidth: true
                            text: parent.error.length > 0 ? qsTr("Couldn't download the rest of this message: %1").arg(parent.error)
                                                          : qsTr("Downloading the full message…")
                            color: parent.error.length > 0 ? win.danger : win.dim
                            font.pixelSize: 12
                            wrapMode: Text.Wrap
                            SequentialAnimation on opacity {
                                running: win.partial && (backend.currentThread.loadError || "").length === 0
                                loops: Animation.Infinite
                                onRunningChanged: if (!running) loadNotice.opacity = 1
                                NumberAnimation { from: 1; to: 0.4; duration: 700 }
                                NumberAnimation { from: 0.4; to: 1; duration: 700 }
                            }
                        }
                        Link { visible: parent.error.length > 0; text: qsTr("Try again"); tint: theme.accent; onClicked: backend.retryLoad() }
                    }

                    // Remote content notice
                    RowLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 14
                        spacing: 4
                        visible: !win.showPlain && backend.currentThread.hasRemote === true && !backend.currentThread.remoteAllowed
                        Text {
                            Layout.fillWidth: true
                            text: qsTr("Remote images are blocked so senders can't see when you open this.")
                            color: win.dim
                            font.pixelSize: 12
                            wrapMode: Text.Wrap
                        }
                        Link { text: qsTr("Load images"); tint: theme.accent; onClicked: backend.loadRemoteImages() }
                        Link { text: qsTr("Always for this sender"); onClicked: backend.trustSenderImages() }
                    }

                    Link {
                        Layout.alignment: Qt.AlignRight
                        Layout.topMargin: 8
                        visible: (backend.currentThread.html || "").length > 0
                        text: win.showPlain ? qsTr("Formatted (V)") : qsTr("Plain text (V)")
                        onClicked: win.showPlain = !win.showPlain
                    }

                    // HTML mail is shown on paper: it is designed for a white background.
                    Rectangle {
                        Layout.fillWidth: true
                        Layout.topMargin: 8
                        Layout.preferredHeight: htmlView.implicitHeight + 40
                        visible: !win.showPlain && (backend.currentThread.html || "").length > 0
                        radius: win.smallCorner
                        color: "#ffffff"
                        border.color: theme.light ? win.line : "transparent"
                        clip: true
                        TextEdit {
                            id: htmlView
                            x: 20; y: 20
                            width: parent.width - 40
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
                        Layout.topMargin: 18
                        visible: win.showPlain || (backend.currentThread.html || "").length === 0
                        // Rich text only to get book-like leading; the body is escaped first.
                        text: "<div style=\"white-space: pre-wrap; line-height: 128%\">"
                              + win.escapeHtml(backend.currentThread.body || qsTr("(This message has no text content.)")) + "</div>"
                        font.pixelSize: 15
                        color: win.ink
                        wrapMode: Text.Wrap
                        textFormat: TextEdit.RichText
                        readOnly: true
                        selectByMouse: true
                        selectionColor: win.selected
                        selectedTextColor: win.strong
                        activeFocusOnPress: false
                    }

                    // Later messages of the conversation, folded.
                    Rectangle {
                        Layout.fillWidth: true
                        Layout.topMargin: 32
                        visible: win.later.length > 0
                        height: 1
                        color: win.line
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.topMargin: 6
                        Layout.leftMargin: -10
                        Layout.rightMargin: -10
                        spacing: 0
                        visible: win.later.length > 0
                        Repeater {
                            model: win.later
                            delegate: ConversationRow { required property var modelData; message: modelData }
                        }
                    }
                }

                Text {
                    anchors.centerIn: parent
                    width: Math.min(parent.width - 64, 360)
                    visible: !win.hasThread
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    text: qsTr("Select a message to read it. J and K move through the list.")
                    color: win.faint
                }
            }
        }

        // ----------------------------------------------------------- status line
        // Like a terminal's status line: sync state on the left, the keys that
        // act on the open message on the right. Every hint can be clicked.
        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 32
            color: win.sunk

            Rule { anchors.top: parent.top; width: parent.width }

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 14
                anchors.rightMargin: 8
                spacing: 2

                Rectangle {
                    id: syncDot
                    width: 6; height: 6; radius: 3
                    color: backend.isSyncing || backend.isSending ? theme.accent : win.faint
                    SequentialAnimation on opacity {
                        running: backend.isSyncing || backend.isSending
                        loops: Animation.Infinite
                        onRunningChanged: if (!running) syncDot.opacity = 1
                        NumberAnimation { from: 1; to: 0.3; duration: 600 }
                        NumberAnimation { from: 0.3; to: 1; duration: 600 }
                    }
                }
                Text {
                    Layout.fillWidth: true
                    Layout.leftMargin: 8
                    text: backend.statusMessage || qsTr("Up to date")
                    font.pixelSize: 12
                    color: win.dim
                    elide: Text.ElideRight
                    MouseArea {
                        anchors.fill: parent
                        enabled: !backend.isSyncing
                        onClicked: backend.refresh()
                        ToolTip.visible: containsMouse
                        ToolTip.text: qsTr("Sync now (Ctrl+R)")
                        ToolTip.delay: 600
                        hoverEnabled: true
                    }
                }

                Repeater {
                    model: [
                        { "key": "Space", "label": qsTr("Gist"), "needsThread": true },
                        { "key": "R", "label": qsTr("Reply"), "needsThread": true, "needsFull": true },
                        { "key": "A", "label": qsTr("Reply all"), "needsThread": true, "needsFull": true },
                        { "key": "F", "label": qsTr("Forward"), "needsThread": true, "needsFull": true },
                        win.inArchiveOrTrash ? { "key": "I", "label": qsTr("To Inbox"), "needsThread": true }
                                             : { "key": "E", "label": qsTr("Archive"), "needsThread": true },
                        { "key": "H", "label": qsTr("Snooze"), "needsThread": true },
                        { "key": "#", "label": backend.activeFolder === "trash" ? qsTr("Delete forever") : qsTr("Delete"), "needsThread": true },
                        { "key": "U", "label": backend.currentThread.isUnread ? qsTr("Mark read") : qsTr("Mark unread"), "needsThread": true },
                        { "key": "Ctrl+K", "label": qsTr("Commands"), "needsThread": false }
                    ]
                    delegate: T.AbstractButton {
                        id: hint
                        required property var modelData
                        enabled: modelData.needsFull ? win.complete : !modelData.needsThread || win.hasThread
                        opacity: enabled ? 1 : 0.4
                        implicitHeight: 26
                        implicitWidth: hintRow.implicitWidth + 14
                        focusPolicy: Qt.NoFocus
                        onClicked: win.runKey(modelData.key)
                        background: Rectangle { radius: win.smallCorner; color: hint.hovered ? win.hover : "transparent" }
                        contentItem: Item {
                            Row {
                                id: hintRow
                                anchors.centerIn: parent
                                spacing: 6
                                Kbd { text: hint.modelData.key; anchors.verticalCenter: parent.verticalCenter }
                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: hint.modelData.label
                                    font.pixelSize: 12
                                    color: hint.hovered ? win.strong : win.dim
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------ undo bar
    // After archive, delete, move, snooze or send: a few seconds to take it back.
    Rectangle {
        id: undoBar
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 44
        z: 5
        visible: backend.undoLabel.length > 0
        width: undoRow.implicitWidth + 24
        height: 38
        radius: win.corner
        color: win.raised
        border.color: win.line
        RowLayout {
            id: undoRow
            anchors.centerIn: parent
            spacing: 10
            Text { text: backend.undoLabel; color: win.strong; font.pixelSize: 13 }
            T.AbstractButton {
                id: undoButton
                implicitHeight: 26
                implicitWidth: undoInner.implicitWidth + 14
                focusPolicy: Qt.NoFocus
                onClicked: backend.undo()
                background: Rectangle { radius: win.smallCorner; color: undoButton.hovered ? win.hover : "transparent" }
                contentItem: Item {
                    Row {
                        id: undoInner
                        anchors.centerIn: parent
                        spacing: 6
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            text: qsTr("Undo")
                            color: theme.accent
                            font.pixelSize: 13
                            font.weight: Font.DemiBold
                        }
                        Kbd { anchors.verticalCenter: parent.verticalCenter; text: "Z" }
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------- snooze menu
    Popup {
        id: snoozeMenu
        anchors.centerIn: Overlay.overlay
        width: 320
        modal: true
        focus: true
        padding: 6
        property var choices: []
        function openMenu() {
            if (!win.hasThread || backend.currentThread.folder !== "inbox") return
            choices = backend.snoozeChoices()
            open()
            snoozeList.currentIndex = 0
            snoozeList.forceActiveFocus()
        }
        function choose(i) {
            if (i < 0 || i >= choices.length) return
            close()
            backend.snoozeCurrent(choices[i].until)
        }
        Overlay.modal: Rectangle { color: Qt.rgba(0, 0, 0, theme.light ? 0.15 : 0.35) }
        background: Rectangle { color: win.canvas; radius: win.corner; border.color: win.line }
        contentItem: ColumnLayout {
            spacing: 2
            Text {
                Layout.leftMargin: 10
                Layout.topMargin: 6
                Layout.bottomMargin: 4
                text: qsTr("Snooze until…")
                font.weight: Font.DemiBold
                color: win.strong
            }
            ListView {
                id: snoozeList
                Layout.fillWidth: true
                implicitHeight: contentHeight
                interactive: false
                model: snoozeMenu.choices
                keyNavigationEnabled: true
                Keys.onReturnPressed: snoozeMenu.choose(currentIndex)
                Keys.onEnterPressed: snoozeMenu.choose(currentIndex)
                Keys.onPressed: (event) => {
                    const n = parseInt(event.text)
                    if (n >= 1 && n <= snoozeMenu.choices.length) { snoozeMenu.choose(n - 1); event.accepted = true }
                }
                delegate: T.AbstractButton {
                    id: snoozeRow
                    required property var modelData
                    required property int index
                    width: ListView.view.width
                    implicitHeight: 34
                    onClicked: snoozeMenu.choose(index)
                    hoverEnabled: true
                    onHoveredChanged: if (hovered) snoozeList.currentIndex = index
                    background: Rectangle {
                        radius: win.smallCorner
                        color: snoozeRow.ListView.isCurrentItem ? win.selected : "transparent"
                    }
                    contentItem: RowLayout {
                        spacing: 10
                        Item { implicitWidth: 0 }
                        Kbd { text: snoozeRow.index + 1 }
                        Text { Layout.fillWidth: true; text: snoozeRow.modelData.label; color: win.strong }
                        Text { text: snoozeRow.modelData.when; color: win.dim; font.pixelSize: 12; font.features: { "tnum": 1 } }
                        Item { implicitWidth: 2 }
                    }
                }
            }
        }
    }

    // ------------------------------------------------------ command palette
    // Ctrl+K: every action by name, and mail from every folder.
    Popup {
        id: palette
        x: Math.round((win.width - width) / 2)
        y: 64
        width: Math.min(580, win.width - 80)
        modal: true
        focus: true
        padding: 0
        property var items: []
        property var commands: []
        property int current: 0

        function commandList() {
            const c = []
            const add = (label, key, run, ok) => { if (ok === undefined || ok) c.push({ "kind": "command", "label": label, "key": key, "run": run }) }
            add(qsTr("New message"), "C", () => composeDialog.openNew(), backend.hasAccounts)
            add(qsTr("Reply"), "R", () => composeDialog.openReply(false, ""), win.complete)
            add(qsTr("Reply all"), "A", () => composeDialog.openReply(true, ""), win.complete)
            add(qsTr("Forward"), "F", () => composeDialog.openForward(), win.complete)
            add(qsTr("Get the gist (AI summary)"), "Space", () => backend.primaryAction(), win.hasThread)
            add(qsTr("Draft a reply with AI"), "D", () => backend.generateReply("normal"), win.complete)
            add(qsTr("Archive"), "E", () => backend.archiveCurrent(), win.hasThread && backend.activeFolder !== "archive")
            add(qsTr("Snooze"), "H", () => snoozeMenu.openMenu(), win.hasThread && backend.currentThread.folder === "inbox")
            add(qsTr("Unsnooze"), "", () => backend.unsnoozeCurrent(), win.hasThread && (backend.currentThread.snoozedUntil || 0) > 0)
            add(qsTr("Delete"), "#", () => backend.deleteCurrent(), win.hasThread)
            add(qsTr("Move to Inbox"), "I", () => backend.moveCurrentToInbox(), win.hasThread && win.inArchiveOrTrash)
            add(backend.currentThread.isStarred ? qsTr("Unstar") : qsTr("Star"), "S", () => backend.toggleStarCurrent(), win.hasThread)
            add(backend.currentThread.isUnread ? qsTr("Mark read") : qsTr("Mark unread"), "U", () => backend.toggleReadCurrent(), win.hasThread)
            add(qsTr("Unsubscribe"), "", () => backend.unsubscribeCurrent(), win.hasThread && (backend.currentThread.listUnsubscribe || "").length > 0)
            add(qsTr("Load images"), "", () => backend.loadRemoteImages(), win.hasThread && backend.currentThread.hasRemote === true)
            add(qsTr("Undo: %1").arg(backend.undoLabel), "Z", () => backend.undo(), backend.undoLabel.length > 0)
            add(qsTr("Go to Inbox"), "G I", () => { backend.selectFolder("inbox"); backend.setCategory("important") })
            add(qsTr("Go to Other"), "G O", () => { backend.selectFolder("inbox"); backend.setCategory("other") }, backend.splitInbox)
            add(qsTr("Go to Starred"), "G S", () => backend.selectFolder("starred"))
            add(qsTr("Go to Snoozed"), "G Z", () => backend.selectFolder("snoozed"))
            add(qsTr("Go to Sent"), "G T", () => backend.selectFolder("sent"))
            add(qsTr("Go to Archive"), "G A", () => backend.selectFolder("archive"))
            add(qsTr("Go to Trash"), "G D", () => backend.selectFolder("trash"))
            if (backend.accounts.length > 1) {
                add(qsTr("Show all accounts"), "Ctrl+0", () => backend.selectAccount(""))
                for (let i = 0; i < backend.accounts.length; ++i) {
                    const a = backend.accounts[i]
                    add(qsTr("Show only %1").arg(a.email), i < 9 ? "Ctrl+" + (i + 1) : "", () => backend.selectAccount(a.id))
                }
            }
            add(qsTr("Sync now"), "Ctrl+R", () => backend.refresh())
            add(qsTr("Settings"), "Ctrl+,", () => settingsDialog.open())
            add(qsTr("Add account"), "", () => accountDialog.openNew())
            add(qsTr("Keyboard shortcuts"), "?", () => helpDialog.open())
            return c
        }
        function openPalette() {
            commands = commandList()
            paletteField.text = ""
            refilter()
            open()
            paletteField.forceActiveFocus()
        }
        // Every word typed must start a word of the label ("go arc" finds
        // "Go to Archive"), or appear in it.
        function matches(label, q) {
            const words = q.split(/\s+/).filter(w => w.length > 0)
            const l = label.toLowerCase()
            return words.every(w => l.includes(w))
        }
        function refilter() {
            const q = paletteField.text.trim().toLowerCase()
            const cmds = commands.filter(c => q.length === 0 || matches(c.label, q)).slice(0, q.length > 0 ? 6 : 9)
            const mail = backend.quickSearch(paletteField.text).map(m => ({
                "kind": "mail", "label": m.subject, "sub": m.senderName + " · " + m.date, "row": m }))
            let out = cmds.concat(mail)
            if (q.length > 0)
                out.push({ "kind": "search", "label": qsTr("Search this folder for “%1”").arg(paletteField.text.trim()), "key": "" })
            items = out
            current = 0
        }
        function run(i) {
            const it = items[i]
            if (!it) return
            close()
            if (it.kind === "command") it.run()
            else if (it.kind === "mail") backend.openResult(it.row)
            else searchInput.text = paletteField.text.trim()
        }

        Overlay.modal: Rectangle { color: Qt.rgba(0, 0, 0, theme.light ? 0.15 : 0.35) }
        background: Rectangle { color: win.canvas; radius: win.corner; border.color: win.line }
        contentItem: ColumnLayout {
            spacing: 0
            Field {
                id: paletteField
                Layout.fillWidth: true
                Layout.margins: 8
                leftPadding: 32
                placeholderText: qsTr("Type a command, or search mail")
                Glyph { x: 10; anchors.verticalCenter: parent.verticalCenter; d: win.icons.search; size: 15; tint: win.faint }
                onTextChanged: paletteDebounce.restart()
                Timer { id: paletteDebounce; interval: 90; onTriggered: palette.refilter() }
                Keys.onDownPressed: palette.current = Math.min(palette.items.length - 1, palette.current + 1)
                Keys.onUpPressed: palette.current = Math.max(0, palette.current - 1)
                Keys.onReturnPressed: { paletteDebounce.stop(); palette.refilter(); palette.run(palette.current) }
                Keys.onEnterPressed: { paletteDebounce.stop(); palette.refilter(); palette.run(palette.current) }
            }
            Rule {}
            ListView {
                id: paletteList
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(contentHeight, 380)
                Layout.topMargin: 4
                Layout.bottomMargin: 4
                clip: true
                model: palette.items
                currentIndex: palette.current
                highlightMoveDuration: 0
                boundsBehavior: Flickable.StopAtBounds
                delegate: T.AbstractButton {
                    id: paletteRow
                    required property var modelData
                    required property int index
                    readonly property bool isMail: modelData.kind === "mail"
                    width: ListView.view.width
                    implicitHeight: isMail ? 46 : 34
                    hoverEnabled: true
                    onHoveredChanged: if (hovered) palette.current = index
                    onClicked: palette.run(index)
                    background: Rectangle {
                        anchors.fill: parent
                        anchors.leftMargin: 6
                        anchors.rightMargin: 6
                        radius: win.smallCorner
                        color: palette.current === paletteRow.index ? win.selected : "transparent"
                    }
                    contentItem: RowLayout {
                        spacing: 10
                        Item { implicitWidth: 8 }
                        Glyph {
                            visible: !paletteRow.isMail
                            d: paletteRow.modelData.kind === "search" ? win.icons.search : "M5 12h14 M13 6l6 6-6 6"
                            size: 15
                            tint: win.faint
                        }
                        Rectangle {
                            visible: paletteRow.isMail
                            width: 24; height: 24; radius: 12
                            color: win.avatarColor(((paletteRow.modelData.row || {}).senderEmail || "").toLowerCase())
                            Text {
                                anchors.centerIn: parent
                                text: (paletteRow.modelData.row || {}).initials || ""
                                font.pixelSize: 10
                                font.weight: Font.DemiBold
                                color: "#ffffff"
                            }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0
                            Text {
                                Layout.fillWidth: true
                                text: paletteRow.modelData.label || qsTr("(No subject)")
                                color: win.strong
                                elide: Text.ElideRight
                            }
                            Text {
                                Layout.fillWidth: true
                                visible: paletteRow.isMail
                                text: paletteRow.modelData.sub || ""
                                font.pixelSize: 12
                                color: win.dim
                                elide: Text.ElideRight
                            }
                        }
                        Kbd { visible: (paletteRow.modelData.key || "").length > 0; text: paletteRow.modelData.key || "" }
                        Item { implicitWidth: 8 }
                    }
                }
            }
            Text {
                Layout.fillWidth: true
                Layout.margins: 14
                visible: palette.items.length === 0
                text: qsTr("Nothing matches.")
                color: win.dim
            }
        }
    }

    // ------------------------------------------------------------- compose
    Sheet {
        id: composeDialog
        width: Math.min(win.width - 80, 760)
        height: Math.min(win.height - 60, 640)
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
                color: win.hover
                border.color: theme.accent
                border.width: 2
                radius: win.corner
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

        function clearForm() {
            error = ""; inReplyTo = ""; references = ""; isForward = false; waiting = false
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
            clearForm()
            open()
            toField.forceActiveFocus()
        }
        function openReply(all, draft) {
            const ctx = backend.replyContext(all)
            if (!ctx.to) return
            clearForm()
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
            clearForm()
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
        function openDraft(d) {
            if (!backend.hasAccounts) { accountDialog.openNew(); return }
            clearForm()
            selectAccount(d.accountId)
            toField.text = d.to || ""
            ccField.text = d.cc || ""
            showCc.checked = ccField.text.length > 0
            subjectField.text = d.subject || ""
            bodyArea.text = d.body || ""
            open()
            bodyArea.forceActiveFocus()
        }
        function openMailto(link) {
            if (!backend.hasAccounts) { accountDialog.openNew(); return }
            const m = backend.parseMailto(link)
            clearForm()
            toField.text = m.to || ""
            ccField.text = m.cc || ""
            bccField.text = m.bcc || ""
            showCc.checked = ccField.text.length > 0 || bccField.text.length > 0
            subjectField.text = m.subject || ""
            bodyArea.text = m.body || ""
            open()
            // Not "(cond ? a : b).forceActiveFocus()": after open() with no
            // semicolon, JavaScript reads that as open()(…).
            const first = toField.text.length > 0 ? subjectField : toField
            first.forceActiveFocus()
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
            waiting = error.length === 0
        }

        // Set when this composer's message is on its way. Sending waits a
        // few seconds (Undo send); the composer closes meanwhile and comes
        // back if the send is undone or fails.
        property bool waiting: false
        Connections {
            target: backend
            function onSendQueued() { if (composeDialog.waiting) composeDialog.close() }
            function onSendFinished() {
                if (!composeDialog.visible || composeDialog.waiting) { composeDialog.clearForm(); composeDialog.close() }
            }
            function onSendCancelled() { if (composeDialog.waiting) { composeDialog.waiting = false; composeDialog.open() } }
            function onSendFailed(err) {
                composeDialog.error = err
                if (composeDialog.waiting) { composeDialog.waiting = false; composeDialog.open() }
            }
        }

        Shortcut { sequence: "Ctrl+Return"; enabled: composeDialog.visible && !backend.isSending; onActivated: composeDialog.send() }
        Shortcut { sequence: "Escape"; enabled: composeDialog.visible && !backend.isSending; onActivated: composeDialog.close() }

        ColumnLayout {
            anchors.fill: parent
            spacing: 6

            RowLayout {
                Layout.fillWidth: true
                Label { color: win.dim; text: qsTr("From"); Layout.preferredWidth: 60 }
                Choice {
                    id: fromBox
                    Layout.fillWidth: true
                    model: backend.accounts
                    textRole: "email"
                }
            }
            RowLayout {
                Layout.fillWidth: true
                Label { color: win.dim; text: qsTr("To"); Layout.preferredWidth: 60 }
                Field { id: toField; Layout.fillWidth: true; selectByMouse: true; placeholderText: qsTr("name@example.com, …") }
                CheckBox { id: showCc; text: qsTr("Cc/Bcc") }
            }
            RowLayout {
                Layout.fillWidth: true
                visible: showCc.checked
                Label { color: win.dim; text: qsTr("Cc"); Layout.preferredWidth: 60 }
                Field { id: ccField; Layout.fillWidth: true; selectByMouse: true }
            }
            RowLayout {
                Layout.fillWidth: true
                visible: showCc.checked
                Label { color: win.dim; text: qsTr("Bcc"); Layout.preferredWidth: 60 }
                Field { id: bccField; Layout.fillWidth: true; selectByMouse: true }
            }
            RowLayout {
                Layout.fillWidth: true
                Label { color: win.dim; text: qsTr("Subject"); Layout.preferredWidth: 60 }
                Field { id: subjectField; Layout.fillWidth: true; selectByMouse: true }
            }
            ScrollView {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Area {
                    id: bodyArea
                    font.pixelSize: 14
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
                        radius: win.smallCorner
                        color: "transparent"
                        border.color: win.line
                        RowLayout {
                            id: attRow
                            anchors.fill: parent
                            anchors.leftMargin: 8
                            spacing: 4
                            Glyph { d: win.icons.clip; size: 13 }
                            Text { Layout.maximumWidth: 150; text: filename; color: win.strong; font.pixelSize: 12; elide: Text.ElideMiddle }
                            Text { text: sizeLabel; visible: sizeLabel.length > 0; color: win.faint; font.pixelSize: 12 }
                            IconButton { d: win.icons.close; size: 12; implicitWidth: 24; implicitHeight: 24; tip: qsTr("Remove"); onClicked: attachmentModel.remove(index) }
                        }
                    }
                }
            }
            ErrorText { text: composeDialog.error }
            RowLayout {
                Layout.fillWidth: true
                Btn {
                    text: qsTr("Attach files")
                    flat: true
                    enabled: !backend.isSending
                    onClicked: attachDialog.open()
                }
                Text { text: qsTr("Ctrl+Enter sends. Drop files here to attach them."); color: win.faint; font.pixelSize: 12 }
                Item { Layout.fillWidth: true }
                BusyIndicator { running: backend.isSending; visible: running; Layout.preferredWidth: 24; Layout.preferredHeight: 24 }
                Btn { text: qsTr("Discard"); enabled: !backend.isSending; onClicked: { composeDialog.clearForm(); composeDialog.close() } }
                Btn {
                    text: backend.isSending ? qsTr("Sending…") : qsTr("Send")
                    enabled: !backend.isSending
                    highlighted: true
                    onClicked: composeDialog.send()
                }
            }
        }
    }

    // -------------------------------------------------------------- account
    Sheet {
        id: accountDialog
        width: 480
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

            Choice {
                id: providerBox
                Layout.fillWidth: true
                model: ["Gmail", "Outlook / Microsoft 365", "Fastmail", "iCloud", "Yahoo", qsTr("Other (IMAP/SMTP)")]
                onActivated: accountDialog.applyPreset()
            }
            Choice {
                id: authBox
                Layout.fillWidth: true
                visible: accountDialog.canOAuth
                model: [providerBox.currentIndex === 0 ? qsTr("Sign in with Google") : qsTr("Sign in with Microsoft"),
                        qsTr("App password")]
            }
            Field { id: emailField; Layout.fillWidth: true; placeholderText: qsTr("Email address"); selectByMouse: true; inputMethodHints: Qt.ImhEmailCharactersOnly }
            Field { id: nameField; Layout.fillWidth: true; placeholderText: qsTr("Your name (shown to recipients)"); selectByMouse: true }
            Field {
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
                font.pixelSize: 12
                color: win.dim
                text: qsTr("Most providers require an app password for IMAP when two-factor sign-in is on. Gist keeps it in your system keyring, not on disk.")
            }
            CheckBox { id: advanced; text: qsTr("Server settings"); visible: providerBox.currentIndex !== 5 }
            GridLayout {
                Layout.fillWidth: true
                visible: accountDialog.showServers
                columns: 2
                Field { id: imapHost; Layout.fillWidth: true; placeholderText: qsTr("IMAP server"); selectByMouse: true }
                Field { id: imapPort; Layout.preferredWidth: 80; placeholderText: "993"; validator: IntValidator { bottom: 1; top: 65535 } }
                Field { id: smtpHost; Layout.fillWidth: true; placeholderText: qsTr("SMTP server"); selectByMouse: true }
                Field { id: smtpPort; Layout.preferredWidth: 80; placeholderText: "465"; validator: IntValidator { bottom: 1; top: 65535 } }
                Field { id: userField; Layout.fillWidth: true; Layout.columnSpan: 2; placeholderText: qsTr("Username (defaults to the email address)"); selectByMouse: true }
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
                Btn { text: qsTr("Cancel"); onClicked: accountDialog.close() }
                Btn {
                    text: accountDialog.useOAuth ? qsTr("Sign in in browser") : qsTr("Save")
                    enabled: !accountDialog.waiting && emailField.text.length > 0
                    highlighted: true
                    onClicked: accountDialog.submit()
                }
            }
        }
    }

    // ------------------------------------------------------------- settings
    Sheet {
        id: settingsDialog
        width: Math.min(win.width - 80, 560)
        height: Math.min(win.height - 60, 560)
        title: qsTr("Settings")
        property var s: ({})
        property string error: ""
        property string saved: ""
        readonly property var providers: ["ollama", "anthropic", "openai", "gemini"]
        readonly property string provider: providers[providerSel.currentIndex] || "ollama"
        readonly property var undoSendChoices: [0, 5, 10, 20]
        // Account ids AI apps may see; empty means all.
        property var mcpAccounts: []
        function toggleMcpAccount(id, on) {
            let list = mcpAccounts.length === 0 ? backend.accounts.map(a => a.id) : mcpAccounts.slice()
            list = list.filter(a => a !== id)
            if (on) list.push(id)
            // "-" matches no account: every box unchecked means none, not all.
            mcpAccounts = list.length === backend.accounts.length ? [] : list.length === 0 ? ["-"] : list
        }

        onAboutToShow: {
            s = backend.loadSettings()
            error = ""; saved = ""
            providerSel.currentIndex = Math.max(0, providers.indexOf(s.ai_provider))
            loadProviderFields()
            notifySel.currentIndex = Math.max(0, ["all", "important", "off"].indexOf(s.notify_mode))
            splitBox.checked = s.inbox_split !== false
            mcpChanges.checked = s.mcp_allow_changes !== false
            mcpSend.checked = s.mcp_allow_send === true
            mcpAccounts = (s.mcp_accounts || "").split(",").filter(a => a.length > 0)
            undoSendSel.currentIndex = Math.max(0, settingsDialog.undoSendChoices.indexOf(s.undo_send_seconds))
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
                "inbox.split": splitBox.checked ? "1" : "0",
                "mcp.allow_changes": mcpChanges.checked ? "1" : "0",
                "mcp.allow_send": mcpSend.checked ? "1" : "0",
                "mcp.accounts": mcpAccounts.join(","),
                "send.undo_seconds": String(undoSendChoices[undoSendSel.currentIndex]),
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
                TabButton { text: qsTr("AI apps") }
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
                            Rectangle { width: 6; height: 6; radius: 3; color: modelData.color || theme.accent }
                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 0
                                Text { text: modelData.email; color: win.strong; font.pixelSize: 13 }
                                Text {
                                    text: modelData.imapHost + ", " + (modelData.auth === "password" ? qsTr("password in keyring") : qsTr("OAuth"))
                                    color: win.dim; font.pixelSize: 12
                                }
                            }
                            Btn { text: qsTr("Edit"); flat: true; onClicked: { settingsDialog.close(); accountDialog.openEdit(modelData) } }
                            Btn {
                                text: qsTr("Remove")
                                flat: true
                                onClicked: confirmRemove.ask(modelData)
                            }
                        }
                    }
                    Btn { text: qsTr("Add account"); onClicked: { settingsDialog.close(); accountDialog.openNew() } }
                    Item { Layout.fillHeight: true }
                }

                // AI
                ColumnLayout {
                    spacing: 8
                    Choice {
                        id: providerSel
                        Layout.fillWidth: true
                        model: [qsTr("Ollama (local, private)"), "Anthropic Claude", qsTr("OpenAI or compatible"), "Google Gemini"]
                        onActivated: settingsDialog.loadProviderFields()
                    }
                    Field { id: modelField; Layout.fillWidth: true; placeholderText: qsTr("Model"); selectByMouse: true }
                    Field {
                        id: urlField
                        Layout.fillWidth: true
                        visible: settingsDialog.provider === "ollama" || settingsDialog.provider === "openai"
                        placeholderText: qsTr("Server URL")
                        selectByMouse: true
                    }
                    Field {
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
                        font.pixelSize: 12
                        color: win.dim
                        text: settingsDialog.provider === "ollama"
                              ? qsTr("Runs on your machine: install Ollama, then run `ollama pull %1`. Nothing leaves your computer.").arg(modelField.text || "llama3.2")
                              : qsTr("The open email is sent to this provider when you ask for a summary, draft or answer.")
                    }
                    Item { Layout.fillHeight: true }
                }

                // AI apps: gist-mcp
                ColumnLayout {
                    spacing: 8
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        color: win.ink
                        text: qsTr("Claude, Cursor and other AI apps can read your mail through gist-mcp, which comes with Gist. Your mail goes from this computer to the AI app you connect, and nowhere else.")
                    }
                    Label { color: win.dim; text: qsTr("Claude Code: run this in a terminal") }
                    RowLayout {
                        Layout.fillWidth: true
                        Field {
                            id: mcpCommand
                            Layout.fillWidth: true
                            readOnly: true
                            selectByMouse: true
                            font.family: "IBM Plex Mono"
                            text: "claude mcp add gist -- gist-mcp"
                        }
                        Btn { text: qsTr("Copy"); onClicked: { mcpCommand.selectAll(); mcpCommand.copy(); mcpCommand.deselect(); settingsDialog.saved = qsTr("Copied.") } }
                    }
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        font.pixelSize: 12
                        color: win.dim
                        text: qsTr("Other apps: add a local (stdio) MCP server whose command is gist-mcp.")
                    }
                    CheckBox {
                        id: mcpChanges
                        Layout.leftMargin: -8
                        text: qsTr("Let AI apps archive, star, snooze and mark mail")
                    }
                    CheckBox {
                        id: mcpSend
                        Layout.leftMargin: -8
                        text: qsTr("Let AI apps send mail without asking (replies open here to check otherwise)")
                    }
                    Label {
                        visible: backend.accounts.length > 1
                        color: win.dim
                        text: qsTr("Accounts AI apps can see")
                    }
                    Repeater {
                        model: backend.accounts.length > 1 ? backend.accounts : []
                        delegate: CheckBox {
                            required property var modelData
                            Layout.leftMargin: -8
                            text: modelData.email
                            checked: settingsDialog.mcpAccounts.length === 0 || settingsDialog.mcpAccounts.indexOf(modelData.id) >= 0
                            onToggled: settingsDialog.toggleMcpAccount(modelData.id, checked)
                        }
                    }
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        font.pixelSize: 12
                        color: win.dim
                        text: qsTr("AI apps never see Trash, sign-in codes or security messages.")
                    }
                    Item { Layout.fillHeight: true }
                }

                // General
                ColumnLayout {
                    spacing: 8
                    Label { color: win.dim; text: qsTr("Desktop notifications for new mail") }
                    Choice {
                        id: notifySel
                        Layout.fillWidth: true
                        model: [qsTr("All new mail"), qsTr("Important only (high priority, starred, people you've written to)"), qsTr("Off")]
                    }
                    CheckBox {
                        id: splitBox
                        Layout.leftMargin: -8
                        text: qsTr("Split the Inbox into Important (people) and Other (newsletters, notifications)")
                    }
                    Label { color: win.dim; text: qsTr("Time to undo a sent message") }
                    Choice {
                        id: undoSendSel
                        Layout.fillWidth: true
                        model: [qsTr("Send at once"), qsTr("5 seconds"), qsTr("10 seconds"), qsTr("20 seconds")]
                    }
                    Label { color: win.dim; text: qsTr("Name used to sign AI drafts") }
                    Field { id: signatureField; Layout.fillWidth: true; placeholderText: qsTr("Defaults to the account name"); selectByMouse: true }
                    Item { Layout.fillHeight: true }
                }

                // Sign-in (OAuth client registration)
                ColumnLayout {
                    spacing: 8
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.Wrap
                        font.pixelSize: 12
                        color: win.dim
                        text: qsTr("Browser sign-in needs an OAuth client of type “Desktop app”, registered in Google Cloud Console or Microsoft Entra. See README → OAuth setup.")
                    }
                    Field { id: googleId; Layout.fillWidth: true; placeholderText: qsTr("Google client ID"); selectByMouse: true }
                    Field {
                        id: googleSecret
                        Layout.fillWidth: true
                        echoMode: TextInput.Password
                        placeholderText: settingsDialog.s.google_client_secret_set ? qsTr("Google client secret (saved; type to replace)") : qsTr("Google client secret")
                        selectByMouse: true
                    }
                    Field { id: msId; Layout.fillWidth: true; placeholderText: qsTr("Microsoft application (client) ID"); selectByMouse: true }
                    Item { Layout.fillHeight: true }
                }
            }
            ErrorText { text: settingsDialog.error }
            RowLayout {
                Layout.fillWidth: true
                Text { text: settingsDialog.saved; color: win.dim; font.pixelSize: 12 }
                Item { Layout.fillWidth: true }
                Btn { text: qsTr("Close"); onClicked: settingsDialog.close() }
                Btn {
                    text: qsTr("Save")
                    visible: tabs.currentIndex > 0
                    highlighted: true
                    onClicked: settingsDialog.save()
                }
            }
        }
    }

    Sheet {
        id: confirmRemove
        title: qsTr("Remove account?")
        property var account: ({})
        function ask(acc) { account = acc; open() }
        standardButtons: Dialog.Cancel | Dialog.Ok
        Text {
            width: 360
            wrapMode: Text.Wrap
            color: win.ink
            text: qsTr("Gist will forget %1 and delete its downloaded mail and saved password from this computer. Mail on the server is not touched.").arg(confirmRemove.account.email || "")
        }
        onAccepted: settingsDialog.error = backend.removeAccount(account.id)
    }

    // ------------------------------------------------------------ shortcuts
    Sheet {
        id: helpDialog
        width: 520
        title: qsTr("Keyboard shortcuts")
        standardButtons: Dialog.Close

        GridLayout {
            anchors.fill: parent
            columns: 2
            columnSpacing: 12
            rowSpacing: 6

            Repeater {
                model: [
                    { "key": "J / K", "desc": qsTr("Next / previous conversation") },
                    { "key": "N / P", "desc": qsTr("Next / previous message in the conversation") },
                    { "key": "Space", "desc": qsTr("Get the gist (AI summary)") },
                    { "key": "R / A", "desc": qsTr("Reply / reply all") },
                    { "key": "F", "desc": qsTr("Forward (with attachments)") },
                    { "key": "V", "desc": qsTr("Switch formatted / plain text") },
                    { "key": "D", "desc": qsTr("Draft a reply with AI") },
                    { "key": "C", "desc": qsTr("Compose") },
                    { "key": "E", "desc": qsTr("Archive") },
                    { "key": "# / Del", "desc": qsTr("Delete (in Trash: delete forever)") },
                    { "key": "I", "desc": qsTr("Move back to Inbox") },
                    { "key": "H", "desc": qsTr("Snooze") },
                    { "key": "Z", "desc": qsTr("Undo archive, delete, move, snooze or send") },
                    { "key": "S", "desc": qsTr("Star / unstar") },
                    { "key": "U", "desc": qsTr("Mark read / unread") },
                    { "key": "G then I/S/T/A/D", "desc": qsTr("Go to Inbox / Starred / Sent / Archive / Trash") },
                    { "key": "G then O/Z", "desc": qsTr("Go to Other / Snoozed") },
                    { "key": "Ctrl+K", "desc": qsTr("Commands and mail search") },
                    { "key": "Ctrl+1…9 / 0", "desc": qsTr("Show one account / all accounts") },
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
                        Item {
                            Layout.preferredWidth: 132
                            implicitHeight: 18
                            Kbd { text: modelData.key }
                        }
                        Text { Layout.fillWidth: true; text: modelData.desc; color: win.ink }
                    }
                }
            }
        }
    }
}
