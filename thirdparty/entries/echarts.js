// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.
//
// echarts.js - Apache ECharts, tree-shaken to what the studio's charts need (CSP spike, 24 Nov 2026; W1, 2 Dec 2026): bar, line,
// pie, scatter, heatmap, gauge, funnel and treemap series; grid, title, tooltip, legend, dataset and visualMap components; both
// renderers. Charts are registered by name; add a chart type here, not by importing the whole library.
import * as echarts from "echarts/core";
import { BarChart, LineChart, PieChart, ScatterChart, HeatmapChart, GaugeChart, FunnelChart, TreemapChart } from "echarts/charts";
import { GridComponent, TitleComponent, TooltipComponent, LegendComponent, DatasetComponent, VisualMapComponent } from "echarts/components";
import { SVGRenderer, CanvasRenderer } from "echarts/renderers";

echarts.use([BarChart, LineChart, PieChart, ScatterChart, HeatmapChart, GaugeChart, FunnelChart, TreemapChart,
    GridComponent, TitleComponent, TooltipComponent, LegendComponent, DatasetComponent, VisualMapComponent, SVGRenderer, CanvasRenderer]);

export const init = echarts.init;
export { echarts };
