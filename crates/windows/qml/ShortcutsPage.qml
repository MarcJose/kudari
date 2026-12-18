// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "qrc:/qml/form" as FormCard
import io.github.marcjose.kudari.qt

// The shortcuts of Windows, where no dialog of KDE changes them: the global one that shows
// and hides the window, and those of the actions inside it.
FormCard.FormCardPage {
    id: root

    required property var controller
    readonly property var shortcuts: JSON.parse(controller.shortcutsJson)
    property string toggle: controller.toggleShortcut()
    property string refused: ""
    // What searches the settings: its `found` holds the actions to mark.
    property var finder: null
    // The icons of Windows, else text.
    property string iconFont

    function t(context, text) {
        return controller.translate(context, text);
    }

    function same(first, second) {
        return first.join(";") === second.join(";");
    }

    title: t("@title Preferences page name", "Shortcuts")

    SearchMarks {
        page: root
        keys: root.finder?.found["shortcuts"] ?? []
    }

    FormCard.FormCard {
        Layout.topMargin: 8

        FormCard.FormRow {
            objectName: "toggle-window-state"
            caption: root.controller.actionText("toggle-window-state")
            description: root.refused === "taken" ? root.t("@info", "Another program already uses this shortcut.")
                : root.refused === "unsupported" ? root.t("@info", "This key cannot be used as a global shortcut.") : ""

            KeySequenceButton {
                controller: root.controller
                sequence: root.toggle
                onChosen: sequence => {
                    root.refused = root.controller.setToggleShortcut(sequence) ? ""
                        : root.controller.toggleShortcutSupported(sequence) ? "taken" : "unsupported";
                    root.toggle = root.controller.toggleShortcut();
                }
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: 16

        Repeater {
            // By number, so that the rows and their focus stay when a shortcut changes.
            model: root.shortcuts.length

            delegate: FormCard.FormRow {
                id: row

                required property int index
                readonly property var modelData: root.shortcuts[index]

                objectName: modelData.name
                caption: root.controller.actionText(modelData.name)

                KeySequenceButton {
                    controller: root.controller
                    actionText: row.caption
                    sequence: row.modelData.sequences.join("; ")
                    onChosen: sequence => root.controller.setShortcut(row.modelData.name, sequence)
                }

                ToolButton {
                    enabled: row.modelData.sequences.length > 0
                    text: root.iconFont.length > 0 ? "\uE711" : "✕"
                    font.family: root.iconFont.length > 0 ? root.iconFont : font.family
                    ToolTip.text: root.t("@info:tooltip", "Remove the shortcut")
                    ToolTip.visible: hovered
                    // As long as Windows waits for its own tooltips.
                    ToolTip.delay: Qt.styleHints.mouseDoubleClickInterval
                    // Each row has one: the name says for which.
                    Accessible.name: root.controller.translateWith("@action:button", "Remove the shortcut for %1", row.caption)
                    onClicked: root.controller.setShortcut(row.modelData.name, "")
                }

                ToolButton {
                    enabled: !root.same(row.modelData.sequences, row.modelData.defaults)
                    text: root.iconFont.length > 0 ? "\uE7A7" : "↺"
                    font.family: root.iconFont.length > 0 ? root.iconFont : font.family
                    ToolTip.text: root.t("@info:tooltip", "Back to the default")
                    ToolTip.visible: hovered
                    // As long as Windows waits for its own tooltips.
                    ToolTip.delay: Qt.styleHints.mouseDoubleClickInterval
                    Accessible.name: root.controller.translateWith("@action:button", "Back to the default for %1", row.caption)
                    onClicked: root.controller.setShortcut(row.modelData.name, row.modelData.defaults.join(";"))
                }
            }
        }
    }
}
