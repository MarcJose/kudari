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
    // What the search has for the text in its field: see kudari_core::search.
    readonly property var hits: field.text.trim().length > 0 ? JSON.parse(controller.searchSettings(field.text)) : []
    // The keys that a page marks, by the id of the page: the hit that was opened last.
    property var found: ({})

    // Opens the page of a hit and marks it there for a moment. Without a chosen one, it is the
    // first.
    function open(index) {
        const hit = hits[Math.max(0, index)];
        if (!hit) {
            return;
        }
        current = modules.findIndex(entry => entry.id === hit.page);
        found = hit.key.length > 0 ? {[hit.page]: [hit.key]} : {};
        marking.restart();
    }

    // Opens on the page with the id `module`, or on the first, in the middle of the screen:
    // the window of the terminals, which Qt would center it on, may still be sliding in.
    function show(module) {
        field.clear();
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

    Timer {
        id: marking

        interval: 3000
        onTriggered: root.found = {}
    }

    Shortcut {
        sequences: [StandardKey.Find]
        onActivated: {
            field.forceActiveFocus(Qt.ShortcutFocusReason);
            field.selectAll();
        }
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        ColumnLayout {
            Layout.fillWidth: false
            Layout.preferredWidth: 280
            Layout.topMargin: 12
            spacing: 8

            TextField {
                id: field

                Layout.fillWidth: true
                Layout.leftMargin: 12
                Layout.rightMargin: 12
                placeholderText: root.controller.translate("@label:textbox", "Find a setting")
                Accessible.name: placeholderText
                rightPadding: magnifier.visible ? magnifier.width + 20 : leftPadding
                onTextChanged: results.currentIndex = 0
                onAccepted: root.open(results.currentIndex)
                Keys.onEscapePressed: clear()
                Keys.onDownPressed: (results.visible ? results : navigation).forceActiveFocus(Qt.TabFocusReason)

                Label {
                    id: magnifier

                    anchors.right: parent.right
                    anchors.rightMargin: 12
                    anchors.verticalCenter: parent.verticalCenter
                    visible: root.iconFont.length > 0
                    text: "\uE721"
                    font.family: root.iconFont
                    color: palette.placeholderText
                    Accessible.ignored: true
                }
            }

            ListView {
                id: navigation

                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: field.text.trim().length === 0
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

            // What the search found, in place of the pages.
            ListView {
                id: results

                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: root.hits.length > 0
                model: root.hits
                clip: true
                spacing: 2
                Keys.onReturnPressed: root.open(currentIndex)
                Keys.onEnterPressed: root.open(currentIndex)
                Keys.onEscapePressed: {
                    field.clear();
                    field.forceActiveFocus(Qt.BacktabFocusReason);
                }
                Keys.onUpPressed: {
                    if (currentIndex > 0) {
                        decrementCurrentIndex();
                    } else {
                        field.forceActiveFocus(Qt.BacktabFocusReason);
                    }
                }

                ScrollBar.vertical: ScrollBar {}

                delegate: ItemDelegate {
                    id: hit

                    required property var modelData
                    required property int index

                    x: 8
                    width: ListView.view.width - 16
                    text: modelData.place.length > 0 ? modelData.label + ", " + modelData.place : modelData.label
                    highlighted: ListView.isCurrentItem
                    onClicked: {
                        results.currentIndex = index;
                        root.open(index);
                    }

                    contentItem: ColumnLayout {
                        spacing: 2

                        Label {
                            Layout.fillWidth: true
                            text: hit.modelData.label
                            wrapMode: Text.Wrap
                        }

                        Label {
                            Layout.fillWidth: true
                            visible: text.length > 0
                            text: hit.modelData.place
                            font.pixelSize: 12
                            color: palette.placeholderText
                            wrapMode: Text.Wrap
                        }
                    }
                }
            }

            Label {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.leftMargin: 20
                Layout.rightMargin: 20
                visible: !navigation.visible && !results.visible
                text: root.controller.translate("@info:placeholder", "No matching settings")
                color: palette.placeholderText
                wrapMode: Text.Wrap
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
            page.setSource("qrc:/qt/qml/io/github/marcjose/kudari/windows/qml/ShortcutsPage.qml", {controller: controller, iconFont: iconFont, finder: root});
        } else {
            page.setSource("qrc:/qt/qml/io/github/marcjose/kudari/qt/qml/SettingsPage.qml", {controller: controller, pageId: id, finder: root});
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
