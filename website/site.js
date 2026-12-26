// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

// The key on the start page sends the terminal up and brings it down again. Without this file,
// the terminal stays where it is and the key does not show.
const key = document.querySelector(".key");
if (key) {
    const window = document.getElementById("window");
    key.hidden = false;
    key.addEventListener("click", () => {
        const open = key.getAttribute("aria-expanded") !== "true";
        key.setAttribute("aria-expanded", String(open));
        window.classList.toggle("away", !open);
    });
}
