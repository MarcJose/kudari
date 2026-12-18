// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// The settings, laid out like those of Windows 11: the pages on the left, one page on the
// right. What the pages hold comes from kudari-core, the same as on KDE.
ApplicationWindow {
    id: root

    required property var controller
    // The icon of each page. One without an icon here shows only its title.
    readonly property var glyphs: ({
        "window": "\uE737",
        "behavior": "\uE713",
        "appearance": "\uE790",
        "terminal": "\uE756",
        "terminal-behavior": "\uE962",
        "security": "\uE72E"
    })
    // The pages of the core, and the shortcuts, which other desktops have a dialog for.
    readonly property var modules: JSON.parse(controller.settingsPagesJson())
        .map(page => ({id: page.id, glyph: glyphs[page.id] ?? "", text: page.title}))
        .concat([{id: "shortcuts", glyph: "\uE765", text: controller.translate("@title Preferences page name", "Shortcuts")}])
    property string iconFont
    property int current: 0

    // Opens on the page with the id `module`, or on the first, in the middle of the screen:
    // the window of the terminals, which Qt would center it on, may still be sliding in.
    function show(module) {
        current = Math.max(0, modules.findIndex(entry => entry.id === module));
        if (!visible) {
            controller.dialogActive(true);
            x = screen.virtualX + Math.round((screen.width - width) / 2);
            y = screen.virtualY + Math.round((screen.height - height) / 2);
        }
        visible = true;
        raise();
        requestActivate();
        navigation.forceActiveFocus();
    }

    width: 960
    height: 680
    minimumWidth: 640
    minimumHeight: 400
    title: controller.translate("@title:menu", "Settings")
    onClosing: controller.dialogActive(false)

    RowLayout {
        anchors.fill: parent
        spacing: 0

        ListView {
            id: navigation

            Layout.preferredWidth: 280
            Layout.fillHeight: true
            Layout.topMargin: 12
            model: root.modules
            currentIndex: root.current
            onCurrentIndexChanged: root.current = currentIndex
            focus: true
            keyNavigationEnabled: true
            spacing: 2

            delegate: ItemDelegate {
                id: entry

                required property var modelData
                required property int index

                x: 8
                width: ListView.view.width - 16
                // For screen readers and UI Automation; the content shows it with its icon.
                text: modelData.text
                highlighted: ListView.isCurrentItem
                onClicked: root.current = index

                contentItem: RowLayout {
                    spacing: 12

                    Label {
                        visible: root.iconFont.length > 0
                        text: entry.modelData.glyph
                        font.family: root.iconFont
                        font.pixelSize: 16
                    }

                    Label {
                        Layout.fillWidth: true
                        text: entry.modelData.text
                        elide: Text.ElideRight
                    }
                }
            }
        }

        Loader {
            id: page

            Layout.fillWidth: true
            Layout.fillHeight: true
        }
    }

    // Each page is built anew when it is chosen, so that it shows the settings as they are.
    // That of kudari-qt shows all pages of the core, as under KDE.
    function load() {
        const id = modules[current].id;
        if (id === "shortcuts") {
            page.setSource("qrc:/qt/qml/io/github/marcjose/kudari/windows/qml/ShortcutsPage.qml", {controller: controller, iconFont: iconFont});
        } else {
            page.setSource("qrc:/qt/qml/io/github/marcjose/kudari/qt/qml/SettingsPage.qml", {controller: controller, pageId: id});
        }
    }

    onCurrentChanged: {
        if (visible) {
            load();
        }
    }
    onVisibleChanged: {
        if (visible) {
            load();
        } else {
            page.source = "";
        }
    }
}
