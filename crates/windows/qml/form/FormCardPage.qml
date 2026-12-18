// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// A page of settings as Windows 11 shows them: a title above cards, scrolling as a whole.
// The parts of this directory stand in for those of Kirigami Addons, which the settings pages
// of kudari-qt use; they offer what the pages use of them.
ScrollView {
    id: root

    property string title
    default property alias content: column.data

    // Scrolls to a part of the page that does not show as a whole, with some of what is above it.
    function reveal(item) {
        const flickable = contentItem as Flickable;
        const top = item.mapToItem(column, 0, 0).y;
        if (top < flickable.contentY || top + item.height > flickable.contentY + flickable.height) {
            const last = Math.max(0, flickable.contentHeight - flickable.height);
            flickable.contentY = Math.max(0, Math.min(top - flickable.height / 4, last));
        }
    }

    contentWidth: availableWidth
    clip: true
    // The bar of the style shows only while something scrolls, and hardly stands out from a dark
    // page: nothing would tell that a page goes on below.
    ScrollBar.vertical: ScrollBar {
        id: bar

        parent: root
        x: root.width - width
        y: root.topPadding
        height: root.availableHeight

        contentItem: Rectangle {
            implicitWidth: 6
            radius: 3
            color: root.palette.windowText
            opacity: bar.pressed || bar.hovered ? 0.65 : 0.45
            visible: bar.size < 1
        }
    }

    ColumnLayout {
        id: column

        x: 24
        width: Math.min(root.availableWidth - 48, 1000)
        spacing: 4

        Label {
            Layout.topMargin: 20
            Layout.bottomMargin: 8
            text: root.title
            font.pixelSize: 28
            font.weight: Font.DemiBold
        }
    }
}
