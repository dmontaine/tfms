// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//
// The studio's Data model page (W6a): d3-zoom (pan and zoom), d3-drag (a card moved by hand), d3-selection (what they act on) and dagre
// (the layered layout of the cards).  One ES module, served at /vendor/diagram.js.
export { select, pointer } from "d3-selection";
export { zoom, zoomIdentity, zoomTransform } from "d3-zoom";
export { drag } from "d3-drag";
import * as dagre from "@dagrejs/dagre";
export { dagre };
