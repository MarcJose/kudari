// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as Addons

// As Kirigami Addons has it, but without a warning when a Repeater makes it, which gives it its
// parent only afterwards.
Addons.FormDelegateSeparator {
    hMargins: parent?._internal_formcard_margins || Kirigami.Units.largeSpacing
}
