// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//
// univer.js entry - the five open-source sheet feature sets, English locale only, built with code splitting (vendor.sh).
// The plugins are wired one by one, exactly as the presets wire them, minus what tfmd never uses: Univer's network plugin
// (tfmd never lets Univer fetch) and its worker / RPC plugin (no web worker).  Hyphenation patterns (one module per language)
// are dynamic imports inside engine-render: each is its own chunk, fetched from /vendor/ only when a sheet hyphenates in that language.
import { Univer, UniverInstanceType, LocaleType, mergeLocales } from "@univerjs/core";
import { FUniver } from "@univerjs/core/facade";
import { UniverDocsPlugin } from "@univerjs/docs";
import { UniverDocsUIPlugin } from "@univerjs/docs-ui";
import { UniverFormulaEnginePlugin } from "@univerjs/engine-formula";
import { UniverRenderEnginePlugin } from "@univerjs/engine-render";
import { UniverSheetsPlugin } from "@univerjs/sheets";
import { UniverSheetsFormulaPlugin } from "@univerjs/sheets-formula";
import { UniverSheetsFormulaUIPlugin } from "@univerjs/sheets-formula-ui";
import { UniverSheetsNumfmtPlugin } from "@univerjs/sheets-numfmt";
import { UniverSheetsNumfmtUIPlugin } from "@univerjs/sheets-numfmt-ui";
import { UniverSheetsUIPlugin } from "@univerjs/sheets-ui";
import { UniverUIPlugin } from "@univerjs/ui";
import { UniverSheetsFilterPlugin } from "@univerjs/sheets-filter";
import { UniverSheetsFilterUIPlugin } from "@univerjs/sheets-filter-ui";
import { UniverSheetsSortPlugin } from "@univerjs/sheets-sort";
import { UniverSheetsSortUIPlugin } from "@univerjs/sheets-sort-ui";
import { UniverSheetsConditionalFormattingPlugin } from "@univerjs/sheets-conditional-formatting";
import { UniverSheetsConditionalFormattingUIPlugin } from "@univerjs/sheets-conditional-formatting-ui";
import { UniverDataValidationPlugin } from "@univerjs/data-validation";
import { UniverSheetsDataValidationPlugin } from "@univerjs/sheets-data-validation";
import { UniverSheetsDataValidationUIPlugin } from "@univerjs/sheets-data-validation-ui";
import "@univerjs/sheets/facade";
import "@univerjs/ui/facade";
import "@univerjs/docs-ui/facade";
import "@univerjs/sheets-ui/facade";
import "@univerjs/engine-formula/facade";
import "@univerjs/sheets-formula/facade";
import "@univerjs/sheets-numfmt/facade";
import "@univerjs/sheets-formula-ui/facade";
import "@univerjs/sheets-filter/facade";
import "@univerjs/sheets-sort/facade";
import "@univerjs/sheets-conditional-formatting/facade";
import "@univerjs/sheets-data-validation/facade";
import coreEn from "@univerjs/preset-sheets-core/locales/en-US";
import filterEn from "@univerjs/preset-sheets-filter/locales/en-US";
import sortEn from "@univerjs/preset-sheets-sort/locales/en-US";
import cfEn from "@univerjs/preset-sheets-conditional-formatting/locales/en-US";
import dvEn from "@univerjs/preset-sheets-data-validation/locales/en-US";

export { Univer, UniverInstanceType, LocaleType, mergeLocales, FUniver };

/** Create a Univer sheets app in `container` (an element or its id); returns { univer, univerAPI }. */
export function createStudioUniver(container) {
    const univer = new Univer({
        locale: LocaleType.EN_US,
        locales: { [LocaleType.EN_US]: mergeLocales(coreEn, filterEn, sortEn, cfEn, dvEn) },
    });
    const plugins = [
        UniverDocsPlugin,
        UniverRenderEnginePlugin,
        [UniverUIPlugin, { container }],
        UniverDocsUIPlugin,
        [UniverFormulaEnginePlugin, { notExecuteFormula: false }],
        [UniverSheetsPlugin, { notExecuteFormula: false, onlyRegisterFormulaRelatedMutations: false }],
        [UniverSheetsUIPlugin, { protectedRangeShadow: true }],
        UniverSheetsNumfmtPlugin,
        UniverSheetsNumfmtUIPlugin,
        [UniverSheetsFormulaPlugin, { notExecuteFormula: false }],
        UniverSheetsFormulaUIPlugin,
        UniverSheetsFilterPlugin,
        UniverSheetsFilterUIPlugin,
        UniverSheetsSortPlugin,
        UniverSheetsSortUIPlugin,
        UniverSheetsConditionalFormattingPlugin,
        UniverSheetsConditionalFormattingUIPlugin,
        UniverDataValidationPlugin,
        UniverSheetsDataValidationPlugin,
        UniverSheetsDataValidationUIPlugin,
    ];
    for (const plugin of plugins) {
        if (Array.isArray(plugin)) univer.registerPlugin(plugin[0], plugin[1]);
        else univer.registerPlugin(plugin);
    }
    return { univer, univerAPI: FUniver.newAPI(univer) };
}
