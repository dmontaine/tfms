// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//
// echarts.js - Apache ECharts, tree-shaken to what a report page needs (CSP spike, 24 Nov 2026): bar and line series, grid, title,
// tooltip, legend, both renderers. Charts are registered by name; add a chart type here, not by importing the whole library.
import * as echarts from "echarts/core";
import { BarChart, LineChart } from "echarts/charts";
import { GridComponent, TitleComponent, TooltipComponent, LegendComponent } from "echarts/components";
import { SVGRenderer, CanvasRenderer } from "echarts/renderers";

echarts.use([BarChart, LineChart, GridComponent, TitleComponent, TooltipComponent, LegendComponent, SVGRenderer, CanvasRenderer]);

export const init = echarts.init;
export { echarts };
