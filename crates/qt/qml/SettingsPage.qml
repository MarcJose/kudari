// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

pragma ComponentBehavior: Bound

import QtQuick
import QtQml.Models
import "qrc:/qml/form" as FormCard

// A page of the settings as kudari_core::pages describes it, with the parts of the forms of the
// desktop. The description stays as it was when the page opened, so that its controls stay as
// well, with the focus in them; the values and which rows are locked follow the settings.
FormCard.FormCardPage {
    id: root

    required property var controller
    // One of those of settingsPagesJson().
    required property string pageId
    readonly property var page: JSON.parse(controller.settingsPageJson(pageId))
    readonly property var settings: JSON.parse(controller.settingsJson)
    // What searches the settings: its `found` holds the keys to mark for the id of a page.
    property var finder: null
    readonly property var config: settings.config

    function set(key, value) {
        controller.setSetting(key, String(value));
    }

    function isLocked(key) {
        return settings.locked.includes(key);
    }

    // A header and a card for each group. They lie in the page itself, and the rows in their
    // card: the parts of Kirigami Addons look at their neighbors for their corners and lines.
    function sections() {
        const sections = [];
        for (const [index, group] of page.groups.entries()) {
            // The search names a group by its number.
            sections.push({part: "header", name: "group-" + index, title: group.title}, {part: "card", rows: group.rows});
        }
        return sections;
    }

    // What lies in a card: the rows with a line between them, and the notes below their row.
    function parts(rows) {
        const parts = [];
        for (const row of rows) {
            if (parts.length > 0) {
                parts.push({control: "separator"});
            }
            if (row.control === "radio") {
                parts.push(...row.choices.map(choice => ({control: "radio", key: row.key, choice: choice})));
            } else {
                parts.push(row);
            }
            parts.push(...row.notes.map(note => ({control: "note", name: row.key + "-" + note.note, note: note.note, text: note.text})));
        }
        return parts;
    }

    title: page.title

    SearchMarks {
        page: root
        keys: root.finder?.found[root.pageId] ?? []
    }

    Repeater {
        model: root.sections()

        delegate: DelegateChooser {
            role: "part"

            DelegateChoice {
                roleValue: "header"

                FormCard.FormHeader {
                    required property var modelData

                    objectName: modelData.name
                    title: modelData.title
                }
            }

            DelegateChoice {
                roleValue: "card"

                FormCard.FormCard {
                    id: card

                    required property var modelData

                    Repeater {
                        // Hidden, as the lines of Kirigami Addons would take it for the last row.
                        visible: false
                        model: root.parts(card.modelData.rows)
                        delegate: rows
                    }
                }
            }
        }
    }

    DelegateChooser {
        id: rows

        role: "control"

        DelegateChoice {
            roleValue: "separator"

            FormCard.FormDelegateSeparator {}
        }

        DelegateChoice {
            roleValue: "switch"

            FormCard.FormSwitchDelegate {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                text: modelData.label
                description: modelData.description
                checked: root.config[modelData.key] !== modelData.inverted
                onToggled: root.set(modelData.key, checked !== modelData.inverted)
            }
        }

        DelegateChoice {
            roleValue: "number"

            NumberField {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                label: modelData.label
                from: modelData.from
                to: modelData.to
                stepSize: modelData.step
                unit: modelData.unit
                zeroText: modelData.zero
                value: root.config[modelData.key]
                onValueChanged: {
                    if (value !== root.config[modelData.key]) {
                        root.set(modelData.key, value);
                    }
                }
            }
        }

        DelegateChoice {
            roleValue: "slider"

            FormCard.FormSliderDelegate {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                label: modelData.label
                from: modelData.from
                to: modelData.to
                stepSize: 1
                value: root.config[modelData.key]
                valueText: Math.round(value) + " %"
                onValueChanged: {
                    if (Math.round(value) !== root.config[modelData.key]) {
                        root.set(modelData.key, Math.round(value));
                    }
                }
            }
        }

        DelegateChoice {
            roleValue: "choice"

            FormCard.FormComboBoxDelegate {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                text: modelData.label
                description: modelData.description
                model: modelData.choices
                textRole: "text"
                valueRole: "value"
                currentIndex: Math.max(0, modelData.choices.findIndex(choice => choice.value === String(root.config[modelData.key])))
                onActivated: root.set(modelData.key, currentValue)
            }
        }

        DelegateChoice {
            roleValue: "radio"

            FormCard.FormRadioDelegate {
                required property var modelData

                objectName: modelData.key
                text: modelData.choice.text
                description: modelData.choice.description
                checked: modelData.choice.value === root.config[modelData.key]
                onToggled: root.set(modelData.key, modelData.choice.value)
            }
        }

        DelegateChoice {
            roleValue: "text"

            FormCard.FormTextFieldDelegate {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                label: modelData.label
                text: root.config[modelData.key]
                onEditingFinished: root.set(modelData.key, text)
            }
        }

        DelegateChoice {
            roleValue: "lines"

            FormCard.FormTextAreaDelegate {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                label: modelData.label
                text: root.config[modelData.key]
                onEditingFinished: root.set(modelData.key, text)
            }
        }

        DelegateChoice {
            roleValue: "color"

            FormCard.FormColorDelegate {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                text: modelData.label
                color: root.config[modelData.key]
                onColorChanged: {
                    if (String(color) !== root.config[modelData.key]) {
                        root.set(modelData.key, String(color));
                    }
                }
            }
        }

        DelegateChoice {
            roleValue: "optional-color"

            OptionalColor {
                required property var modelData

                objectName: modelData.key
                enabled: !root.isLocked(modelData.key)
                label: modelData.label
                value: root.config[modelData.key]
                fallback: modelData.fallback
                onEdited: value => root.set(modelData.key, value)
            }
        }

        // Not a setting of Kudari but the entry of the system, which can change elsewhere, so
        // the page asks for it whenever it shows.
        DelegateChoice {
            roleValue: "autostart"

            FormCard.FormSwitchDelegate {
                required property var modelData
                readonly property string note: visible ? root.controller.autostartNote() : ""

                objectName: modelData.key
                enabled: note.length === 0
                text: modelData.label
                checked: root.controller.autostart()
                onToggled: {
                    if (!root.controller.setAutostart(checked)) {
                        checked = root.controller.autostart();
                    }
                }
            }
        }

        DelegateChoice {
            roleValue: "shortcuts"

            FormCard.FormButtonDelegate {
                required property var modelData

                objectName: modelData.key
                icon.name: "configure-shortcuts"
                text: modelData.label
                onClicked: root.controller.trigger("options_configure_keybinding")
            }
        }

        DelegateChoice {
            roleValue: "import"

            FormCard.FormButtonDelegate {
                required property var modelData

                objectName: modelData.key
                icon.name: "document-import"
                text: modelData.label
                onClicked: root.controller.askImport()
            }
        }

        DelegateChoice {
            roleValue: "info"

            FormCard.FormTextDelegate {
                required property var modelData

                objectName: modelData.key
                text: modelData.label
            }
        }

        DelegateChoice {
            roleValue: "note"

            FormCard.FormTextDelegate {
                required property var modelData
                // What the lines of the history take, in bytes.
                readonly property var memory: modelData.note.startsWith("history-")
                    ? JSON.parse(root.controller.historyMemory(root.config.HistoryLines)) : null

                function size(bytes) {
                    return modelData.text.replace("%1", Qt.locale().formattedDataSize(bytes));
                }

                objectName: modelData.name
                visible: modelData.note === "history-warning" ? memory.warn : text.length > 0
                text: {
                    switch (modelData.note) {
                    case "history-each":
                        return size(memory.each);
                    case "history-all":
                        return size(memory.all);
                    case "autostart":
                        // Why the switch cannot change it, as when Windows took the choice from
                        // Kudari.
                        return root.visible ? root.controller.autostartNote() : "";
                    default:
                        return modelData.text;
                    }
                }
            }
        }
    }
}
