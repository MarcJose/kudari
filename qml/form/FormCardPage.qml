// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

import QtQuick
import org.kde.kirigamiaddons.formcard as Addons

// A page of the settings. When it opens, a container of its cards takes the focus, which a
// screen reader announced only as "panel": that container takes the title of the page, which
// Kirigami gives the page itself already.
Addons.FormCardPage {
    id: page

    function nameContainers() {
        const first = page.cards.length > 0 ? page.cards[0] : null;
        for (let item = first ? first.parent : null; item && item !== page; item = item.parent) {
            if (item.focus && item.Accessible.name.length === 0) {
                item.Accessible.name = Qt.binding(() => page.title);
            }
        }
    }

    Component.onCompleted: nameContainers()
}
