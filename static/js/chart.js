import { apiFetch, fmtINR, inrCompact, signClass, mfLog } from './api.js';
import { toggleChartMaximize as toggleFs, bindFullscreenListeners } from './chart-fullscreen.js?v=4';
import { bindMultiSelectGlobals, renderMultiSelectOptions, renderSingleSelectOptions, toggleMultiSelectMenu } from './multi-select.js?v=4';
import { computeWindowSummary, aggregateSeriesByInterval, enrichSeriesAnalytics } from './window-metrics.js?v=4';

let chartInstance = null;
let chartPeriod = 'ALL';
let chartInterval = 'daily';
let chartLeftMetric = 'delta_inr';
let chartRightMetric = 'portfolio';
let chartHurdleRate = 12;
let chartOverlays = { tx: false, fy: false, hurdle: false };
let chartStatus = '';
let selectedIsins = new Set();
let selectedCategories = new Set();
let activeChartReqId = 0;
let currentSeries = [];
let currentSummary = null;

export function resizeChart() {
    if (chartInstance) chartInstance.resize();
}

export function toggleChartSeries(seriesName, btnEl) {
    if (!chartInstance) return;
    chartInstance.dispatchAction({ type: 'legendToggleSelect', name: seriesName });
    if (btnEl) btnEl.classList.toggle('opacity-40');
}

function updateSummaryFromRange(startIdx, endIdx) {
    if (!currentSeries.length || !currentSummary) return;
    const sIdx = Math.max(0, Math.min(startIdx, currentSeries.length - 1));
    const eIdx = Math.max(sIdx, Math.min(endIdx, currentSeries.length - 1));
    const isFull = sIdx === 0 && eIdx === currentSeries.length - 1 && chartPeriod === 'ALL';
    const m = computeWindowSummary(currentSeries, currentSummary, sIdx, eIdx, isFull);

    const rangeEl = document.getElementById('chDateRange');
    if (rangeEl) rangeEl.textContent = `${currentSeries[sIdx].date} → ${currentSeries[eIdx].date}`;
    document.getElementById('chInvested').textContent = fmtINR(m.invested);
    const deltaTxt = m.valDelta === null ? '' : ` (${m.valDelta >= 0 ? '+' : ''}${inrCompact.format(m.valDelta)})`;
    document.getElementById('chValue').textContent = `${fmtINR(m.value)}${deltaTxt}`;
    const pnlEl = document.getElementById('chPnl');
    pnlEl.textContent = `${fmtINR(m.pnl)} (${m.pct.toFixed(1)}%)`;
    pnlEl.className = `font-bold ${signClass(m.pnl)}`;
    document.getElementById('chXirr').textContent = `${m.xirr.toFixed(2)}%`;
}

const INTERVAL_OPTS = [
    { value: 'daily', label: 'Daily' },
    { value: 'weekly', label: 'Weekly' },
    { value: 'monthly', label: 'Monthly' },
    { value: 'quarterly', label: 'Quarterly' },
    { value: 'half_yearly', label: 'Half-Yearly' },
    { value: 'annual', label: 'Annual' },
];

function getIntervalDeltaLabel() {
    const found = INTERVAL_OPTS.find(o => o.value === chartInterval);
    const iv = found ? found.label : 'Daily';
    return { delta_inr: `${iv} Δ ₹`, delta_pct: `${iv} Δ %`, cashflow: 'Net Flow ₹', cum_pnl: 'Cum P&L ₹' }[chartLeftMetric] || `${iv} Δ ₹`;
}

const LEFT_AXIS_OPTS = [
    { value: 'delta_inr', label: 'Period Δ ₹' },
    { value: 'delta_pct', label: 'Period Δ %' },
    { value: 'cashflow', label: 'Net Cashflow ₹' },
    { value: 'cum_pnl', label: 'Cumulative P&L ₹' },
];

const RIGHT_AXIS_OPTS = [
    { value: 'portfolio', label: 'Portfolio ₹' },
    { value: 'pnl', label: 'Profit / Loss ₹' },
    { value: 'xirr', label: 'Rolling XIRR %' },
    { value: 'abs_pct', label: 'Abs Gain %' },
    { value: 'multiple', label: 'Wealth Multiple (x)' },
    { value: 'drawdown', label: 'Drawdown %' },
];

const STATUS_OPTS = [
    { value: '', label: 'Active + Exited' },
    { value: 'true', label: 'Active Only' },
    { value: 'false', label: 'Exited Only' },
];

function renderChartDropdowns() {
    const deltaEl = document.getElementById('chDeltaLegendLabel');
    if (deltaEl) deltaEl.textContent = getIntervalDeltaLabel();
    const lSw = document.getElementById('chLeftLegendSwatch');
    if (lSw) lSw.className = `w-2.5 h-2 rounded-xs inline-block ${chartLeftMetric === 'cashflow' ? 'bg-sky-400' : 'bg-gain'}`;
    const showInvested = chartRightMetric === 'portfolio';
    document.getElementById('legBtnInvested')?.classList.toggle('hidden', !showInvested);
    document.getElementById('ovHurdleWrap')?.classList.toggle('hidden', !showInvested);
    const rLbl = document.getElementById('chRightLegendLabel');
    const rSw = document.getElementById('chRightLegendSwatch');
    const meta = { portfolio: ['Value', 'bg-gold'], pnl: ['P&L ₹', 'bg-emerald-400'], xirr: ['XIRR %', 'bg-purple-400'], abs_pct: ['Gain %', 'bg-cyan-400'], multiple: ['Multiple', 'bg-orange-400'], drawdown: ['Drawdown', 'bg-rose-400'] }[chartRightMetric] || ['Value', 'bg-gold'];
    if (rLbl) rLbl.textContent = meta[0];
    if (rSw) rSw.className = `w-2.5 h-0.5 inline-block ${meta[1]}`;
    [['tx', 'btnOvTx'], ['fy', 'btnOvFy'], ['hurdle', 'btnOvHurdle']].forEach(([k, id]) => {
        const b = document.getElementById(id);
        if (b) b.className = chartOverlays[k] ? 'px-1.5 py-0.2 rounded bg-blue-600 text-white font-semibold transition' : 'px-1.5 py-0.2 rounded bg-card text-slate-400 hover:text-white transition';
    });
    renderSingleSelectOptions({
        listId: 'intervalMenuList', labelId: 'intervalMenuLabel',
        options: INTERVAL_OPTS, selectedValue: chartInterval, onSelectFn: 'setChartInterval'
    });
    renderSingleSelectOptions({
        listId: 'leftAxisMenuList', labelId: 'leftAxisMenuLabel',
        options: LEFT_AXIS_OPTS, selectedValue: chartLeftMetric, onSelectFn: 'setChartLeftMetric'
    });
    renderSingleSelectOptions({
        listId: 'rightAxisMenuList', labelId: 'rightAxisMenuLabel',
        options: RIGHT_AXIS_OPTS, selectedValue: chartRightMetric, onSelectFn: 'setChartRightMetric'
    });
    renderSingleSelectOptions({
        listId: 'statusMenuList', labelId: 'statusMenuLabel',
        options: STATUS_OPTS, selectedValue: chartStatus, onSelectFn: 'setChartStatus'
    });
    const cats = ['Equity', 'Debt', 'Hybrid', 'Other'].map(c => ({ value: c, label: c, shortLabel: c }));
    renderMultiSelectOptions({
        listId: 'catMenuList', labelId: 'catMenuLabel', options: cats,
        selectedSet: selectedCategories, emptyLabel: 'All Categories',
        onToggleFn: 'toggleChartCategory', onClearFn: 'clearSelectedChartCategories'
    });
}

export function setChartInterval(val) {
    chartInterval = val;
    toggleMultiSelectMenu('intervalMenu');
    loadChartData();
}

export function setChartLeftMetric(val) {
    chartLeftMetric = val;
    toggleMultiSelectMenu('leftAxisMenu');
    renderChartDropdowns();
    if (currentSeries.length) renderComboChart(currentSeries);
}

export function setChartRightMetric(val) {
    chartRightMetric = val;
    toggleMultiSelectMenu('rightAxisMenu');
    renderChartDropdowns();
    if (currentSeries.length) renderComboChart(currentSeries);
}

export function toggleChartOverlay(key) {
    chartOverlays[key] = !chartOverlays[key];
    renderChartDropdowns();
    if (currentSeries.length) renderComboChart(currentSeries);
}

export function setChartHurdleRate(val) {
    chartHurdleRate = Math.max(1, Math.min(50, Number(val) || 12));
    chartOverlays.hurdle = true;
    renderChartDropdowns();
    if (currentSeries.length) {
        currentSeries = enrichSeriesAnalytics(currentSeries, chartHurdleRate);
        renderComboChart(currentSeries);
    }
}

export function setChartStatus(val) {
    chartStatus = val;
    toggleMultiSelectMenu('statusMenu');
    selectedIsins.clear();
    loadChartData();
}

function setChartLoading(loading) {
    document.getElementById('chartLoadingOverlay')?.classList.toggle('hidden', !loading);
}

function showChartEmpty(msg) {
    const emptyEl = document.getElementById('chartEmptyOverlay');
    const textEl = document.getElementById('chartEmptyText');
    if (textEl) textEl.textContent = msg || 'No funds matched the selected chart filters.';
    emptyEl?.classList.remove('hidden');
    if (chartInstance) chartInstance.clear();
    document.getElementById('chInvested').textContent = fmtINR(0);
    document.getElementById('chValue').textContent = fmtINR(0);
    document.getElementById('chPnl').textContent = `${fmtINR(0)} (0.0%)`;
    document.getElementById('chXirr').textContent = '0.00%';
    renderMultiSelectOptions({
        listId: 'fundMenuList', labelId: 'fundMenuLabel', options: [],
        selectedSet: selectedIsins, emptyLabel: 'All Funds',
        onToggleFn: 'toggleChartFund', onClearFn: 'clearSelectedChartFunds'
    });
}

export function resetChartFilters() {
    selectedIsins.clear();
    selectedCategories.clear();
    chartStatus = '';
    setChartPeriod('ALL');
}

export function toggleChartMaximize() {
    return toggleFs(resizeChart);
}

export function toggleChartCategory(cat) {
    if (selectedCategories.has(cat)) selectedCategories.delete(cat);
    else selectedCategories.add(cat);
    selectedIsins.clear();
    loadChartData();
}

export function clearSelectedChartCategories() {
    selectedCategories.clear();
    selectedIsins.clear();
    loadChartData();
}

export function setChartPeriod(p) {
    chartPeriod = p;
    document.querySelectorAll('.period-btn').forEach(b => {
        b.className = b.dataset.period === p
            ? 'period-btn px-1.5 sm:px-2 py-0.5 rounded-md text-[10px] sm:text-[11px] font-medium bg-blue-600 text-white'
            : 'period-btn px-1.5 sm:px-2 py-0.5 rounded-md text-[10px] sm:text-[11px] font-medium text-slate-400';
    });
    loadChartData();
}

export function onChartFilterChange() {
    selectedIsins.clear();
    loadChartData();
}

export function toggleChartFund(isin) {
    if (selectedIsins.has(isin)) selectedIsins.delete(isin);
    else selectedIsins.add(isin);
    loadChartData();
}

export function clearSelectedChartFunds() {
    selectedIsins.clear();
    loadChartData();
}

export async function openChartForIsin(isin) {
    selectedCategories.clear();
    chartStatus = '';
    selectedIsins = new Set([isin]);
    if (window.switchTab) await window.switchTab('chart');
}

export async function loadChartData() {
    bindFullscreenListeners(resizeChart);
    bindMultiSelectGlobals();
    renderChartDropdowns();

    const isClientAgg = ['quarterly', 'half_yearly', 'annual'].includes(chartInterval);
    const params = new URLSearchParams();
    if (chartPeriod && chartPeriod !== 'ALL') params.set('period', chartPeriod);
    params.set('interval', isClientAgg ? 'daily' : chartInterval);
    if (selectedCategories.size > 0) params.set('category', Array.from(selectedCategories).join(','));
    if (chartStatus) params.set('active_only', chartStatus);
    if (selectedIsins.size > 0) params.set('isin', Array.from(selectedIsins).join(','));

    const reqId = ++activeChartReqId;
    const t0 = performance.now();
    mfLog.debug('Chart', `Loading series (reqId=${reqId}, period=${chartPeriod}, interval=${chartInterval}, isins=${selectedIsins.size})`);
    document.getElementById('chartEmptyOverlay')?.classList.add('hidden');
    setChartLoading(true);

    let data;
    try {
        const res = await apiFetch(`/api/portfolio-history?${params.toString()}`);
        if (reqId !== activeChartReqId) {
            mfLog.debug('Chart', `Discarded superseded chart response (reqId=${reqId} < active=${activeChartReqId})`);
            return;
        }
        if (!res.ok) {
            const err = await res.json().catch(() => ({}));
            mfLog.warn('Chart', `Empty or error chart response: ${err.error || res.status}`);
            showChartEmpty(err.error || 'No funds matched the selected filters.');
            return;
        }
        data = await res.json();
    } catch (err) {
        if (reqId === activeChartReqId) {
            mfLog.error('Chart', 'Chart data fetch failed', err);
            showChartEmpty('Unable to load chart data.');
        }
        return;
    } finally {
        if (reqId === activeChartReqId) setChartLoading(false);
    }

    const tAgg = performance.now();
    currentSeries = enrichSeriesAnalytics(aggregateSeriesByInterval(data.series || [], chartInterval), chartHurdleRate);
    currentSummary = data.summary;
    mfLog.debug('Chart', `Prepared ${currentSeries.length} points from ${(data.series || []).length} raw rows in ${(performance.now() - tAgg).toFixed(1)}ms (total ${(performance.now() - t0).toFixed(1)}ms)`);
    document.getElementById('chartUpdateBadge').textContent = data.summary.update_status;
    updateSummaryFromRange(0, currentSeries.length - 1);

    const uniqueFunds = new Map();
    data.available_funds.forEach(f => { if (!uniqueFunds.has(f.isin)) uniqueFunds.set(f.isin, f); });
    const fundOpts = Array.from(uniqueFunds.values()).map(f => ({
        value: f.isin, label: f.fund_name, shortLabel: f.fund_name.split('-')[0].trim()
    }));
    renderMultiSelectOptions({
        listId: 'fundMenuList', labelId: 'fundMenuLabel', options: fundOpts,
        selectedSet: selectedIsins, emptyLabel: 'All Funds',
        onToggleFn: 'toggleChartFund', onClearFn: 'clearSelectedChartFunds'
    });

    renderComboChart(currentSeries);
}

function renderComboChart(series) {
    const tRender = performance.now();
    const dom = document.getElementById('performanceChart');
    if (!chartInstance) {
        mfLog.debug('Chart', 'Initializing ECharts dark instance');
        chartInstance = echarts.init(dom, 'dark');
        chartInstance.on('datazoom', () => {
            const opt = chartInstance.getOption();
            const dz = opt?.dataZoom?.[0];
            if (!dz || !currentSeries.length) return;
            const len = currentSeries.length - 1;
            const sIdx = dz.startValue != null ? dz.startValue : Math.round(((dz.start ?? 0) / 100) * len);
            const eIdx = dz.endValue != null ? dz.endValue : Math.round(((dz.end ?? 100) / 100) * len);
            mfLog.debug('Chart', `DataZoom window updated -> indices [${sIdx}..${eIdx}]`);
            updateSummaryFromRange(sIdx, eIdx);
        });
    }

    const deltaLabel = getIntervalDeltaLabel();
    const isLeftPct = chartLeftMetric === 'delta_pct';
    const showInvested = chartRightMetric === 'portfolio';
    const isPct = ['xirr', 'abs_pct', 'drawdown'].includes(chartRightMetric);
    const isMult = chartRightMetric === 'multiple';
    const shortDates = series.map(p => p.date);
    const invested = series.map(p => p.invested_amount);
    const rightData = series.map(p => ({ portfolio: p.current_value, pnl: p.profit_loss, xirr: p.xirr, abs_pct: p.absolute_gain_pct, multiple: p.wealthMultiple, drawdown: p.drawdownPct }[chartRightMetric] ?? p.current_value));
    const rightColor = { portfolio: '#facc15', pnl: '#34d399', xirr: '#c084fc', abs_pct: '#22d3ee', multiple: '#fb923c', drawdown: '#fb7185' }[chartRightMetric] || '#facc15';
    const dailyChg = series.map(p => {
        if (chartLeftMetric === 'cashflow') {
            const net = -(p.daily_cashflow || 0);
            return { value: net, itemStyle: { color: net >= 0 ? '#38bdf8' : '#fbbf24' } };
        }
        const val = chartLeftMetric === 'cum_pnl' ? p.profit_loss : (isLeftPct ? p.daily_change_pct : p.daily_change);
        return { value: val, itemStyle: { color: val >= 0 ? '#4ade80' : '#f87171' } };
    });
    const txPoints = chartOverlays.tx ? series.reduce((acc, p, idx) => {
        if (Math.abs(p.daily_cashflow || 0) > 0.01) {
            const isBuy = p.daily_cashflow < 0;
            const yVal = showInvested ? invested[idx] : rightData[idx];
            acc.push({ coord: [idx, yVal], itemStyle: { color: isBuy ? '#4ade80' : '#fbbf24' }, value: isBuy ? 'Buy' : 'Sell' });
        }
        return acc;
    }, []) : [];
    const fyLines = chartOverlays.fy ? series.reduce((acc, p, idx) => {
        if (idx > 0 && p.fy !== series[idx - 1].fy) acc.push({ xAxis: idx, name: `FY ${p.fy}`, label: { formatter: `FY ${p.fy}`, color: '#94a3b8', fontSize: 9 } });
        return acc;
    }, []) : [];
    const zeroLine = ['pnl', 'xirr', 'abs_pct', 'drawdown'].includes(chartRightMetric) ? [{ yAxis: 0, lineStyle: { color: '#64748b', type: 'dashed', width: 1 }, label: { show: false } }] : [];

    chartInstance.setOption({
        backgroundColor: 'transparent',
        tooltip: {
            trigger: 'axis',
            axisPointer: { type: 'cross' },
            backgroundColor: '#181b23',
            borderColor: '#2a2f3d',
            textStyle: { color: '#e6e9ef', fontSize: 12 },
            formatter: function (params) {
                const pt = series[params[0].dataIndex];
                return `
                  <div style="font-weight:700;margin-bottom:4px">${pt.date} <span style="color:#94a3b8">(${pt.quarter})</span></div>
                  <div>Current Value: <b style="color:#facc15">${fmtINR(pt.current_value)}</b></div>
                  <div>Invested: <b style="color:#60a5fa">${fmtINR(pt.invested_amount)}</b></div>
                  <div>Profit / Loss: <b style="color:${pt.profit_loss >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(pt.profit_loss)} (${pt.absolute_gain_pct.toFixed(1)}%)</b></div>
                  <div>${deltaLabel}: <b style="color:${pt.daily_change >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(pt.daily_change)} (${(pt.daily_change_pct || 0).toFixed(2)}%)</b></div>
                  <div>Net Flow: <b>${fmtINR(-(pt.daily_cashflow || 0))}</b> • Multiple: <b>${(pt.wealthMultiple || 0).toFixed(2)}x</b></div>
                  <div>Rolling XIRR: <b>${pt.xirr.toFixed(2)}%</b> • Drawdown: <b style="color:#fb7185">${(pt.drawdownPct || 0).toFixed(1)}%</b></div>
                `;
            }
        },
        legend: { show: false, data: ['Period Change', 'Invested Amount', 'Current Value', 'Hurdle'] },
        grid: { left: 42, right: 44, top: 30, bottom: 54 },
        xAxis: { type: 'category', data: shortDates, axisLabel: { color: '#94a3b8', fontSize: 10, margin: 6 } },
        yAxis: [
            { type: 'value', name: '', axisLabel: { color: '#94a3b8', fontSize: 10, margin: 4, formatter: v => isLeftPct ? `${v.toFixed(1)}%` : inrCompact.format(v) }, splitLine: { lineStyle: { color: '#262b38' } } },
            { type: 'value', name: '', axisLabel: { color: '#94a3b8', fontSize: 10, margin: 4, formatter: v => isPct ? `${v.toFixed(0)}%` : (isMult ? `${v.toFixed(1)}x` : inrCompact.format(v)) }, splitLine: { show: false } }
        ],
        dataZoom: [
            { type: 'inside', start: 0, end: 100 },
            {
                type: 'slider', height: 22, bottom: 4, left: 44, right: 46,
                borderColor: '#2a2f3d', fillerColor: 'rgba(59,130,246,0.25)',
                textStyle: { color: '#f1f5f9', fontWeight: 'bold', fontSize: 10 },
                handleStyle: { color: '#3b82f6', borderColor: '#93c5fd' },
                labelFormatter: idx => shortDates[idx] || ''
            }
        ],
        series: [
            { name: 'Period Change', type: 'bar', yAxisIndex: 0, data: dailyChg, barMaxWidth: 8, ...(fyLines.length ? { markLine: { symbol: 'none', silent: true, lineStyle: { color: '#475569', type: 'dashed', width: 1 }, data: fyLines } } : {}) },
            ...(showInvested ? [{ name: 'Invested Amount', type: 'line', yAxisIndex: 1, data: invested, showSymbol: false, lineStyle: { width: 2, color: '#3b82f6' }, itemStyle: { color: '#3b82f6' }, ...(txPoints.length ? { markPoint: { symbol: 'circle', symbolSize: 6, label: { show: false }, data: txPoints } } : {}) }] : []),
            ...(showInvested && chartOverlays.hurdle ? [{ name: 'Hurdle', type: 'line', yAxisIndex: 1, data: series.map(p => p.hurdleValue), showSymbol: false, lineStyle: { width: 1.5, type: 'dashed', color: '#f59e0b' }, itemStyle: { color: '#f59e0b' } }] : []),
            { name: 'Current Value', type: 'line', yAxisIndex: 1, data: rightData, showSymbol: false, lineStyle: { width: 2.5, color: rightColor }, itemStyle: { color: rightColor }, ...(!showInvested && txPoints.length ? { markPoint: { symbol: 'circle', symbolSize: 6, label: { show: false }, data: txPoints } } : {}), ...(zeroLine.length ? { markLine: { symbol: 'none', silent: true, data: zeroLine } } : {}) }
        ]
    }, true);
    mfLog.debug('Chart', `ECharts setOption completed in ${(performance.now() - tRender).toFixed(1)}ms`);
}

