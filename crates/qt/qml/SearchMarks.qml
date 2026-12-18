// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

import QtQuick
import QtQml.Models

// Marks what the search of the settings found on a page: a frame around each part whose
// `objectName` is one of `keys`. The page scrolls to the first one.
Instantiator {
    id: root

    // Scrolls to a part of it with its reveal().
    required property Item page
    required property var keys
    property list<Item> marked: []

    function refresh() {
        const found = [];
        const search = item => {
            if (keys.includes(item.objectName)) {
                found.push(item);
            } else {
                for (const child of item.children) {
                    search(child);
                }
            }
        };
        if (keys.length > 0) {
            search(page);
        }
        marked = found;
        if (page.visible && found.length > 0) {
            page.reveal(found[0]);
        }
    }

    // The parts of a new page have to be there, and in their places. A timer goes with the page,
    // while Qt.callLater() can still call into one that another page just replaced.
    readonly property Timer later: Timer {
        interval: 0
        onTriggered: root.refresh()
    }

    onKeysChanged: later.restart()
    Component.onCompleted: later.restart()

    model: marked

    delegate: Rectangle {
        required property var modelData

        objectName: "search-mark"
        parent: modelData
        anchors.fill: parent
        // The header of Kirigami Addons is as wide as the page, with its title over the card.
        anchors.leftMargin: modelData._horizontalMargin ?? 0
        anchors.rightMargin: anchors.leftMargin
        z: 1
        radius: 4
        color: "transparent"
        border.width: 2
        border.color: palette.highlight
        Accessible.ignored: true
    }

    // KDE keeps a page while another one shows.
    readonly property Connections shown: Connections {
        target: root.page

        function onVisibleChanged() {
            root.later.restart();
        }
    }
}
