// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//
// Namespaced re-exports (the packages share some export names), plus the usual editor setup.
import * as model from "prosemirror-model";
import * as state from "prosemirror-state";
import * as view from "prosemirror-view";
import * as transform from "prosemirror-transform";
import * as commands from "prosemirror-commands";
import * as keymap from "prosemirror-keymap";
import * as history from "prosemirror-history";
import * as inputrules from "prosemirror-inputrules";
import * as dropcursor from "prosemirror-dropcursor";
import * as gapcursor from "prosemirror-gapcursor";
import * as schemaBasic from "prosemirror-schema-basic";
import * as schemaList from "prosemirror-schema-list";

export { model, state, view, transform, commands, keymap, history, inputrules, dropcursor, gapcursor, schemaBasic, schemaList };
