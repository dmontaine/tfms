// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//
// ui5.js - the UI5 Web Components the studio's forms need (CSP spike, 24 Nov 2026). Importing a component module registers its
// custom element. Assets.js registers the theme, i18n and CLDR loaders; each is a dynamic import() of a JSON module, so with
// code splitting every theme and locale is its own chunk, loaded only when used.
import "@ui5/webcomponents/dist/Assets.js";
import { setTheme } from "@ui5/webcomponents-base/dist/config/Theme.js";
import { setDefaultFontLoading } from "@ui5/webcomponents-base/dist/config/Fonts.js";

// By default UI5 injects @font-face rules whose sources are https://cdn.jsdelivr.net/... (measured: 92 font-src violations under the
// console's CSP, and a call to a third-party CDN on any looser policy). Off here; the 72 font is served by us from ui5-fonts.css.
// This runs in the same tick as the imports, before Boot's first await reaches the font step.
setDefaultFontLoading(false);

import "@ui5/webcomponents/dist/Button.js";
import "@ui5/webcomponents/dist/Input.js";
import "@ui5/webcomponents/dist/Label.js";
import "@ui5/webcomponents/dist/DatePicker.js";
import "@ui5/webcomponents/dist/TimePicker.js";
import "@ui5/webcomponents/dist/DateTimePicker.js";
import "@ui5/webcomponents/dist/ComboBox.js";
import "@ui5/webcomponents/dist/ComboBoxItem.js";
import "@ui5/webcomponents/dist/MultiInput.js";
import "@ui5/webcomponents/dist/Token.js";
import "@ui5/webcomponents/dist/Dialog.js";
import "@ui5/webcomponents/dist/TabContainer.js";
import "@ui5/webcomponents/dist/Tab.js";
import "@ui5/webcomponents/dist/Toolbar.js";
import "@ui5/webcomponents/dist/ToolbarButton.js";
import "@ui5/webcomponents/dist/Menu.js";
import "@ui5/webcomponents/dist/MenuItem.js";
import "@ui5/webcomponents/dist/FileUploader.js";
import "@ui5/webcomponents/dist/BusyIndicator.js";
import "@ui5/webcomponents/dist/Toast.js";

import "@ui5/webcomponents-icons/dist/add.js";
import "@ui5/webcomponents-icons/dist/upload.js";
import "@ui5/webcomponents-icons/dist/menu.js";
import "@ui5/webcomponents-icons/dist/accept.js";

export { setTheme };
