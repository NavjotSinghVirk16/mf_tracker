import { apiFetch, fmtINR, inrCompact, signClass, mfLog, partialInfoBadge, ambiguousInfoBadge, formatIsoToDdMmmYyyy, state } from '../core/index.js';
import { toggleChartMaximize as toggleFs, bindFullscreenListeners } from './chart-fullscreen.js';
import { bindMultiSelectGlobals, renderMultiSelectOptions, renderSingleSelectOptions, toggleMultiSelectMenu } from './multi-select.js';
import { computeWindowSummary, aggregateSeriesByInterval, enrichSeriesAnalytics, buildVolumeBubbleBuckets, estimateQuadraticTrendCagr } from './window-metrics.js';
import { buildCycloneOption } from './cyclone-map.js';

let chartInstance = null;
let zoomRafId = 0;
let sliderExpanded = false;
let sliderShrinkTimer = 0;
let chartViewMode = localStorage.getItem('mf_chart_mode') || 'combo';
let lastRenderedViewMode = '';
let prevLeftMetric = 'delta_inr';
let prevRightMetric = 'portfolio';
let seriesKeys = { bar: 'bar_0', invested: 'inv_0', right: 'right_0', tx: 'tx_0' };
let seriesNonce = 0;
let cycloneZoomStack = [];
let cachedActiveFunds = [];
let chartPeriod = 'ALL';
let chartInterval = 'daily';
let chartLeftMetric = 'delta_inr';
let chartRightMetric = 'portfolio';
let chartHurdleRate = null;
let chartHurdleManual = false;
let chartOverlays = { tx: false, fy: false, hurdle: false };
let txBubbleMode = localStorage.getItem('mf_tx_bubble_mode') || 'net';
let visibleSeries = { 'Invested Amount': true, 'Current Value': true, 'Period Change': true };
let currentZoomRange = Array.of(0, 0);
let chartStatus = '';
let selectedIsins = new Set();
let selectedCategories = new Set();
let activeChartReqId = 0;
let currentSeries = [];
let currentSummary = null;

function updateChartStatusIndicator(summaryOrStatus) {
    const badge = document.getElementById('chartUpdateBadge');
    const dot = document.getElementById('chartUpdateDot');
    const txt = document.getElementById('chartUpdateText');
    if (!badge || !dot || !txt) return;
    const s = typeof summaryOrStatus === 'object' && summaryOrStatus ? summaryOrStatus : { update_status: summaryOrStatus };
    const code = s.nav_status_state || (s.update_status === 'Partial Fund NAV' ? 'partial_current' : (s.update_status === 'Exited All' ? 'exited' : 'up_to_date'));
    const fresh = s.nav_fresh_count ?? 0;
    const tot = s.nav_active_total ?? 0;
    const refFmt = s.nav_reference_date ? formatIsoToDdMmmYyyy(s.nav_reference_date) : '';
    const styles = {
        up_to_date: ['border-emerald-500/40 text-emerald-300', 'bg-emerald-400', tot ? `All Fund Values Updated (${fresh}/${tot})` : 'All Fund Values Updated'],
        holiday_uniform: ['border-sky-500/45 text-sky-300', 'bg-sky-400', refFmt ? `NAVs as on ${refFmt} (${tot}/${tot})` : `Holiday / Carry-Forward NAVs (${tot}/${tot})`],
        partial_current: ['border-amber-500/45 text-amber-300', 'bg-amber-400', refFmt ? `Partial Fund NAV (${fresh}/${tot} on ${refFmt})` : `Partial Fund NAV (${fresh}/${tot})`],
        stale_uneven: ['border-orange-500/45 text-orange-300', 'bg-orange-400', refFmt ? `Stale & Uneven NAVs (Latest: ${refFmt})` : 'Stale & Uneven NAVs'],
        no_data: ['border-rose-500/50 text-rose-300', 'bg-rose-500', 'No NAV Data Available'],
        exited: ['border-slate-500/40 text-slate-300', 'bg-slate-400', 'Exited All'],
    };
    const [bCls, dCls, label] = styles[code] || styles.up_to_date;
    badge.className = `group inline-flex items-center justify-center h-6 min-w-6 px-1.5 hover:px-2.5 active:px-2.5 rounded-full bg-bg border text-[10px] leading-none font-medium transition-all duration-200 select-none shrink-0 ${bCls}`;
    dot.className = `w-2 h-2 rounded-full shrink-0 ${dCls}`;
    txt.textContent = label;
}

export function resizeChart() {
    if (chartInstance) chartInstance.resize();
}

export function disposeChart() {
    if (chartInstance) {
        chartInstance.dispose();
        chartInstance = null;
        lastRenderedViewMode = '';
    }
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
    const m = computeWindowSummary(currentSeries, currentSummary, sIdx, eIdx, isFull, chartRightMetric);

    const rangeEl = document.getElementById('chDateRange');
    if (rangeEl) rangeEl.textContent = `${currentSeries[sIdx].date} → ${currentSeries[eIdx].date}`;
    document.getElementById('chInvested').textContent = fmtINR(m.invested);
    const deltaTxt = m.valDelta === null ? '' : ` (${m.valDelta >= 0 ? '+' : ''}${inrCompact.format(m.valDelta)})`;
    document.getElementById('chValue').textContent = `${fmtINR(m.value)}${deltaTxt}`;
    const pBadge = currentSummary.has_partial_history
        ? ` ${partialInfoBadge('Partial CAS history: Value & Cost are exact; P&L & XIRR need prior statements.')}`
        : '';
    const aBadge = currentSummary.has_ambiguous_txs ? ` ${ambiguousInfoBadge()}` : '';
    const pnlEl = document.getElementById('chPnl');
    pnlEl.innerHTML = `${fmtINR(m.pnl)} (${m.pct.toFixed(1)}%)${pBadge}${aBadge}`;
    pnlEl.className = `font-bold inline-flex items-center gap-1 ${signClass(m.pnl)}`;
    const xirrLblEl = document.getElementById('chXirrLabel');
    if (xirrLblEl) xirrLblEl.textContent = m.isAnnualized === false ? 'Return:' : 'XIRR:';
    const xirrEl = document.getElementById('chXirr');
    xirrEl.innerHTML = `${m.xirr.toFixed(2)}%${pBadge}${aBadge}`;
    xirrEl.className = `font-bold text-slate-200 inline-flex items-center gap-1`;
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
    { value: 'portfolio', label: 'Portfolio ₹ (Out-of-Pocket)' },
    { value: 'portfolio_tax', label: 'Portfolio ₹ (Tax Cost Basis)' },
    { value: 'pnl', label: 'Profit / Loss ₹' },
    { value: 'xirr', label: 'Rolling Return / XIRR %' },
    { value: 'abs_pct', label: 'Abs Gain %' },
    { value: 'multiple', label: 'Wealth Multiple (x)' },
    { value: 'drawdown', label: 'Drawdown %' },
];

const STATUS_OPTS = [
    { value: '', label: 'Active + Exited' },
    { value: 'true', label: 'Active Only' },
    { value: 'false', label: 'Exited Only' },
];

function syncChartModeUi() {
    const isCyc = chartViewMode === 'cyclone';
    const bCombo = document.getElementById('btnModeCombo');
    const bCyc = document.getElementById('btnModeCyclone');
    if (bCombo) bCombo.className = !isCyc ? 'px-2 py-0.5 rounded-md bg-blue-600 text-white transition' : 'px-2 py-0.5 rounded-md text-slate-400 hover:text-white transition';
    if (bCyc) bCyc.className = isCyc ? 'px-2 py-0.5 rounded-md bg-blue-600 text-white transition' : 'px-2 py-0.5 rounded-md text-slate-400 hover:text-white transition';
    document.getElementById('btnCycloneZoomOut')?.classList.toggle('hidden', !isCyc || cycloneZoomStack.length === 0);
}

export function setChartViewMode(mode) {
    chartViewMode = mode === 'cyclone' ? 'cyclone' : 'combo';
    localStorage.setItem('mf_chart_mode', chartViewMode);
    syncChartModeUi();
    if (currentSeries.length) renderComboChart(currentSeries);
}

export function zoomOutCyclone() {
    const prev = cycloneZoomStack.pop();
    syncChartModeUi();
    if (prev) setChartPeriod(prev, true);
}

function renderChartDropdowns() {
    syncChartModeUi();
    const deltaEl = document.getElementById('chDeltaLegendLabel');
    if (deltaEl) deltaEl.textContent = getIntervalDeltaLabel();
    const lSw = document.getElementById('chLeftLegendSwatch');
    if (lSw) lSw.className = `w-2.5 h-2 rounded-xs inline-block ${chartLeftMetric === 'cashflow' ? 'bg-sky-400' : 'bg-gain'}`;
    const showInvested = chartRightMetric === 'portfolio' || chartRightMetric === 'portfolio_tax';
    document.getElementById('legBtnInvested')?.classList.toggle('hidden', !showInvested);
    document.getElementById('ovHurdleWrap')?.classList.toggle('hidden', !showInvested);
    const rLbl = document.getElementById('chRightLegendLabel');
    const rSw = document.getElementById('chRightLegendSwatch');
    const meta = { portfolio: ['Value', 'bg-gold'], portfolio_tax: ['Value (Tax)', 'bg-gold'], pnl: ['P&L ₹', 'bg-emerald-400'], xirr: ['XIRR %', 'bg-purple-400'], abs_pct: ['Gain %', 'bg-cyan-400'], multiple: ['Multiple', 'bg-orange-400'], drawdown: ['Drawdown', 'bg-rose-400'] }[chartRightMetric] || ['Value', 'bg-gold'];
    if (rLbl) rLbl.textContent = meta[0];
    if (rSw) rSw.className = `w-2.5 h-0.5 inline-block ${meta[1]}`;
    [['tx', 'btnOvTx'], ['fy', 'btnOvFy'], ['hurdle', 'btnOvHurdle']].forEach(([k, id]) => {
        const b = document.getElementById(id);
        if (b) b.className = chartOverlays[k] ? 'px-1.5 py-0.2 rounded bg-blue-600 text-white font-semibold transition' : 'px-1.5 py-0.2 rounded bg-card text-slate-400 hover:text-white transition';
    });
    const mBtn = document.getElementById('btnTxBubbleMode');
    if (mBtn) {
        mBtn.classList.toggle('hidden', !chartOverlays.tx);
        mBtn.textContent = txBubbleMode === 'split' ? 'Split' : 'Net';
    }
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
    if (key === 'tx' && chartOverlays.tx) seriesKeys.tx = `tx_${++seriesNonce}`;
    renderChartDropdowns();
    if (currentSeries.length) renderComboChart(currentSeries);
}

export function toggleTxBubbleMode() {
    txBubbleMode = txBubbleMode === 'split' ? 'net' : 'split';
    localStorage.setItem('mf_tx_bubble_mode', txBubbleMode);
    renderChartDropdowns();
    if (currentSeries.length) renderComboChart(currentSeries);
}

export function setChartHurdleRate(val) {
    chartHurdleManual = true;
    const base = Number(state.uiConfig?.default_hurdle_rate_pct) || 0;
    chartHurdleRate = Math.max(1, Math.min(50, Number(val) || base));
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
    chartHurdleManual = false;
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

export function setChartPeriod(p, fromBack = false) {
    if (!fromBack) cycloneZoomStack = [];
    chartPeriod = p;
    syncChartModeUi();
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
    const apiPeriod = chartPeriod === '1D' ? '1W' : chartPeriod;
    if (apiPeriod && apiPeriod !== 'ALL') params.set('period', apiPeriod);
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
    const fallbackHurdle = data.summary?.default_hurdle_rate_pct ?? state.uiConfig?.default_hurdle_rate_pct;
    const aggSeries = aggregateSeriesByInterval(data.series || [], chartInterval);
    if (!chartHurdleManual) {
        chartHurdleRate = estimateQuadraticTrendCagr(aggSeries, fallbackHurdle);
        const hIn = document.getElementById('chartHurdleRate');
        if (hIn) hIn.value = chartHurdleRate;
    }
    currentSeries = enrichSeriesAnalytics(aggSeries, chartHurdleRate);
    currentSummary = data.summary;
    currentZoomRange = Array.of(0, Math.max(0, currentSeries.length - 1));
    mfLog.debug('Chart', `Prepared ${currentSeries.length} points from ${(data.series || []).length} raw rows in ${(performance.now() - tAgg).toFixed(1)}ms (total ${(performance.now() - t0).toFixed(1)}ms)`);
    updateChartStatusIndicator(data.summary);
    updateSummaryFromRange(0, currentSeries.length - 1);

    cachedActiveFunds = (data.available_funds || []).filter(f => f.is_active);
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
        bindSliderBalloonEvents(dom);
        chartInstance.on('datazoom', () => {
            if (zoomRafId) return;
            zoomRafId = requestAnimationFrame(() => {
                zoomRafId = 0;
                const dz = chartInstance?.getOption()?.dataZoom?.[0];
                if (!dz || !currentSeries.length) return;
                const len = currentSeries.length - 1;
                const sIdx = dz.startValue != null ? dz.startValue : Math.round(((dz.start ?? 0) / 100) * len);
                const eIdx = dz.endValue != null ? dz.endValue : Math.round(((dz.end ?? 100) / 100) * len);
                currentZoomRange = Array.of(sIdx, eIdx);
                updateSummaryFromRange(sIdx, eIdx);
                if (chartViewMode === 'combo' && chartOverlays.tx) {
                    syncBubbleSeriesOption(false);
                }
            });
        });
        chartInstance.on('click', (params) => {
            const drill = params?.data?.drill;
            if (chartViewMode === 'cyclone' && drill?.period) {
                cycloneZoomStack.push(chartPeriod);
                setChartPeriod(drill.period, true);
            }
        });
        chartInstance.on('legendselectchanged', (params) => {
            if (params?.selected) {
                visibleSeries = { ...visibleSeries, ...params.selected };
                if (chartViewMode === 'combo' && currentSeries.length) {
                    handleLegendSeriesToggle(params.name, Boolean(params.selected[params.name]));
                }
            }
        });
    }

    const deltaLabel = getIntervalDeltaLabel();
    const modeChanged = lastRenderedViewMode !== chartViewMode;
    lastRenderedViewMode = chartViewMode;
    if (chartViewMode === 'cyclone') {
        chartInstance.setOption(buildCycloneOption(series, {
            period: chartPeriod, leftMetric: chartLeftMetric, deltaLabel, activeFunds: cachedActiveFunds
        }), true);
        return;
    }
    const leftChanged = modeChanged || prevLeftMetric !== chartLeftMetric;
    const rightChanged = modeChanged || prevRightMetric !== chartRightMetric;
    const txTurnedOn = chartOverlays.tx && !seriesKeys.txActive;
    seriesKeys.txActive = chartOverlays.tx;
    prevLeftMetric = chartLeftMetric;
    prevRightMetric = chartRightMetric;
    visibleSeries = { 'Invested Amount': true, 'Current Value': true, 'Period Change': true };
    currentZoomRange = Array.of(0, Math.max(0, series.length - 1));
    const sweepMs = rightChanged ? 500 : (txTurnedOn ? 350 : 0);
    const txBubbleSpec = chartOverlays.tx ? build3dBubbleSeries(series, sweepMs) : null;
    const bubbleZeroLine = txBubbleSpec?.allHidden ? [{ yAxis: 0, lineStyle: { color: '#64748b', type: 'dashed', width: 1 }, label: { show: false } }] : [];
    const fyLines = chartOverlays.fy ? series.reduce((acc, p, idx) => {
        if (idx > 0 && p.fy !== series[idx - 1].fy) acc.push({ xAxis: idx, name: `FY ${p.fy}`, label: { formatter: `FY ${p.fy}`, color: '#94a3b8', fontSize: 9 } });
        return acc;
    }, []) : [];
    const zeroLine = ['pnl', 'xirr', 'abs_pct', 'drawdown'].includes(chartRightMetric) ? [{ yAxis: 0, lineStyle: { color: '#64748b', type: 'dashed', width: 1 }, label: { show: false } }] : [];
    const isLeftPct = chartLeftMetric === 'delta_pct';
    const isPct = ['xirr', 'abs_pct', 'drawdown'].includes(chartRightMetric);
    const isMult = chartRightMetric === 'multiple';
    const shortDates = series.map(p => p.date);

    const option = {
        backgroundColor: 'transparent',
        animation: true,
        animationThreshold: 10000000,
        animationDuration: 550,
        animationDurationUpdate: 450,
        animationEasingUpdate: 'cubicOut',
        tooltip: {
            trigger: 'axis',
            axisPointer: { type: 'cross' },
            backgroundColor: '#181b23',
            borderColor: '#2a2f3d',
            textStyle: { color: '#e6e9ef', fontSize: 12 },
            formatter: function (params) {
                const bItem = params.find(p => p.seriesName === 'Tx Volume' && p.data?.bucket);
                const pt = series[params[0].dataIndex];
                const bHtml = bItem ? (() => {
                    const b = bItem.data.bucket;
                    const win = b.startDate === b.endDate ? b.startDate : `${b.startDate} → ${b.endDate}`;
                    return `<div style="margin-top:5px;padding-top:4px;border-top:1px solid #2a2f3d;font-size:11px">
                      <span style="color:#38bdf8;font-weight:600">Volume (${b.count} tx day${b.count === 1 ? '' : 's'}):</span> ${win}<br/>
                      Bought: <b style="color:#38bdf8">${fmtINR(b.buy)}</b> • Redeemed: <b style="color:#f472b6">${fmtINR(b.sell)}</b>
                    </div>`;
                })() : '';
                return `${bHtml}
                  <div style="font-weight:700;margin-bottom:4px">${pt.date} <span style="color:#94a3b8">(${pt.quarter})</span></div>
                  <div>Current Value: <b style="color:#facc15">${fmtINR(pt.current_value)}</b></div>
                  <div>Invested: <b style="color:#60a5fa">${fmtINR(pt.invested_amount)}</b></div>
                  <div>Profit / Loss: <b style="color:${pt.profit_loss >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(pt.profit_loss)} (${pt.absolute_gain_pct.toFixed(1)}%)</b></div>
                  <div>${deltaLabel}: <b style="color:${pt.daily_change >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(pt.daily_change)} (${(pt.daily_change_pct || 0).toFixed(2)}%)</b></div>
                  <div>Net Flow: <b>${fmtINR(-(pt.daily_cashflow || 0))}</b> • Multiple: <b>${(pt.wealthMultiple || 0).toFixed(2)}x</b></div>
                  <div>${pt.is_annualized === false ? 'Simple Return' : 'Rolling XIRR'}: <b style="color:${pt.is_annualized === false ? '#38bdf8' : '#fb923c'}">${pt.xirr.toFixed(2)}%</b> • Drawdown: <b style="color:#fb7185">${(pt.drawdownPct || 0).toFixed(1)}%</b></div>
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
                type: 'slider', brushSelect: false, height: 20, bottom: 4, left: 44, right: 46,
                handleSize: '125%', borderColor: '#2a2f3d', fillerColor: 'rgba(59,130,246,0.25)',
                textStyle: { color: '#f1f5f9', fontWeight: 'bold', fontSize: 10 },
                handleStyle: { color: '#3b82f6', borderColor: '#93c5fd', borderWidth: 1.5 },
                labelFormatter: idx => shortDates[idx] || ''
            }
        ],
        series: buildComboSeriesList(series, { fyLines, zeroLine, txBubbleSpec, bubbleZeroLine, emptyBar: leftChanged && !modeChanged, emptyRight: rightChanged && !modeChanged, emptyTx: (rightChanged || txTurnedOn) && !modeChanged })
    };
    if (modeChanged) {
        chartInstance.setOption(option, true);
    } else if (leftChanged || rightChanged || txTurnedOn) {
        chartInstance.setOption(option, { replaceMerge: ['series'] });
        requestAnimationFrame(() => {
            if (!chartInstance || chartViewMode !== 'combo') return;
            chartInstance.setOption({ series: buildComboSeriesList(series, { fyLines, zeroLine, txBubbleSpec, bubbleZeroLine }) }, { replaceMerge: ['series'] });
        });
    } else {
        chartInstance.setOption(option, { replaceMerge: ['series'] });
    }
    mfLog.debug('Chart', `ECharts setOption completed in ${(performance.now() - tRender).toFixed(1)}ms`);
}

let sliderViscousRaf = 0;

function applySliderHeight(h) {
    if (!chartInstance || chartViewMode !== 'combo') return;
    const t = Math.max(0, Math.min(1, (h - 20) / 26));
    const dz = chartInstance.getOption()?.dataZoom?.[0] || {};
    const keepRange = dz.startValue != null ? { startValue: dz.startValue, endValue: dz.endValue } : { start: dz.start ?? 0, end: dz.end ?? 100 };
    chartInstance.setOption({
        dataZoom: [keepRange, {
            ...keepRange,
            height: Math.round(h),
            handleSize: `${Math.round(125 + 40 * t)}%`,
            borderColor: t > 0.15 ? '#3b82f6' : '#2a2f3d',
            backgroundColor: t > 0.05 ? `rgba(15, 17, 23, ${(0.94 * t).toFixed(2)})` : 'transparent',
            fillerColor: `rgba(59, 130, 246, ${(0.25 + 0.11 * t).toFixed(2)})`,
            textStyle: { fontSize: t > 0.5 ? 11 : 10 }
        }]
    });
}

function setSliderBalloon(expand) {
    if (!chartInstance || chartViewMode !== 'combo' || sliderExpanded === expand) return;
    sliderExpanded = expand;
    cancelAnimationFrame(sliderViscousRaf);
    if (expand) { applySliderHeight(46); return; }
    let curH = 46;
    const settle = () => {
        curH += (20 - curH) * 0.34;
        if (Math.abs(curH - 20) < 0.8) { applySliderHeight(20); return; }
        applySliderHeight(curH);
        sliderViscousRaf = requestAnimationFrame(settle);
    };
    sliderViscousRaf = requestAnimationFrame(settle);
}

function bindSliderBalloonEvents(dom) {
    let pointerActive = false;
    const inZone = (e) => {
        const pt = e.touches?.[0] || e;
        const zone = document.getElementById('sliderTouchZone') || dom;
        const r = zone.getBoundingClientRect();
        return pt.clientX >= r.left - 16 && pt.clientX <= r.right + 16 && pt.clientY >= r.top - 12 && pt.clientY <= r.bottom + 16;
    };
    const expandNow = () => { clearTimeout(sliderShrinkTimer); cancelAnimationFrame(sliderViscousRaf); setSliderBalloon(true); };
    const scheduleShrink = (ms = 40) => {
        clearTimeout(sliderShrinkTimer);
        sliderShrinkTimer = setTimeout(() => { pointerActive = false; setSliderBalloon(false); }, ms);
    };
    const onDown = (e) => { if (inZone(e)) { pointerActive = true; expandNow(); } };
    const onUp = () => { if (pointerActive || sliderExpanded) { pointerActive = false; scheduleShrink(40); } };
    dom.addEventListener('pointerdown', onDown, { capture: true, passive: true });
    dom.addEventListener('touchstart', onDown, { capture: true, passive: true });
    window.addEventListener('pointerup', onUp, { capture: true, passive: true });
    window.addEventListener('pointercancel', onUp, { capture: true, passive: true });
    window.addEventListener('touchend', onUp, { capture: true, passive: true });
    window.addEventListener('touchcancel', onUp, { capture: true, passive: true });
    dom.addEventListener('pointermove', (e) => {
        if (pointerActive) { clearTimeout(sliderShrinkTimer); return; }
        if (e.pointerType === 'mouse') inZone(e) ? expandNow() : (sliderExpanded && scheduleShrink(350));
    }, { capture: true, passive: true });
    dom.addEventListener('mouseleave', () => { if (!pointerActive && sliderExpanded) scheduleShrink(250); });
}

function buildComboSeriesList(series, { fyLines, zeroLine, txBubbleSpec, bubbleZeroLine, emptyBar = false, emptyRight = false, emptyTx = false, emptyInvested = false }) {
    const isLeftPct = chartLeftMetric === 'delta_pct';
    const isTaxBasis = chartRightMetric === 'portfolio_tax';
    const showInvested = chartRightMetric === 'portfolio' || isTaxBasis;
    const invSeries = series.map(p => isTaxBasis ? (p.tax_cost_basis ?? p.invested_amount) : p.invested_amount);
    const rightData = series.map(p => ({ portfolio: p.current_value, portfolio_tax: p.current_value, pnl: p.profit_loss, xirr: p.xirr, abs_pct: p.absolute_gain_pct, multiple: p.wealthMultiple, drawdown: p.drawdownPct }[chartRightMetric] ?? p.current_value));
    const rightColor = { portfolio: '#facc15', portfolio_tax: '#facc15', pnl: '#34d399', xirr: '#fb923c', abs_pct: '#22d3ee', multiple: '#fb923c', drawdown: '#fb7185' }[chartRightMetric] || '#facc15';
    const hasSimpleSeg = chartRightMetric === 'xirr' && series.some(p => p.is_annualized === false);
    const hasAnnSeg = chartRightMetric === 'xirr' && series.some(p => p.is_annualized !== false);
    const dailyChg = series.map(p => {
        if (chartLeftMetric === 'cashflow') {
            const net = -(p.daily_cashflow || 0);
            return { value: net, itemStyle: { color: net >= 0 ? '#38bdf8' : '#fbbf24' } };
        }
        const val = chartLeftMetric === 'cum_pnl' ? p.profit_loss : (isLeftPct ? p.daily_change_pct : p.daily_change);
        return { value: val, itemStyle: { color: val >= 0 ? '#4ade80' : '#f87171' } };
    });
    return [
        ...(emptyBar ? [] : [{ id: seriesKeys.bar, name: 'Period Change', type: 'bar', yAxisIndex: 0, animation: true, animationThreshold: 10000000, progressive: 0, animationDuration: 900, animationEasing: 'cubicOut', data: dailyChg, barMaxWidth: 8, markLine: { symbol: 'none', silent: true, lineStyle: { color: '#475569', type: 'dashed', width: 1 }, data: fyLines } }]),
        ...(showInvested && !emptyRight && !emptyInvested ? [{ id: seriesKeys.invested, name: 'Invested Amount', type: 'line', yAxisIndex: 1, animation: true, animationThreshold: 10000000, progressive: 0, animationDuration: 770, animationEasing: 'linear', data: invSeries, showSymbol: false, lineStyle: { width: 2, color: '#3b82f6' }, itemStyle: { color: '#3b82f6' } }] : []),
        ...(showInvested && chartOverlays.hurdle ? [{ id: 'hurdle_line', name: 'Hurdle', type: 'line', yAxisIndex: 1, animation: true, animationThreshold: 10000000, progressive: 0, animationDuration: 700, animationEasing: 'linear', data: series.map(p => p.hurdleValue), showSymbol: false, lineStyle: { width: 1.5, type: 'dashed', color: '#f59e0b' }, itemStyle: { color: '#f59e0b' } }] : []),
        ...(emptyRight ? [] : (chartRightMetric === 'xirr' && hasSimpleSeg && hasAnnSeg ? [
            { id: `${seriesKeys.right}_simple`, name: 'Simple Return', type: 'line', yAxisIndex: 1, animation: true, animationThreshold: 10000000, progressive: 0, animationDuration: 770, animationEasing: 'linear', connectNulls: false, data: series.map((p, i) => (p.is_annualized === false || (i > 0 && series[i - 1].is_annualized === false)) ? p.xirr : null), showSymbol: false, lineStyle: { width: 2.5, color: '#38bdf8' }, itemStyle: { color: '#38bdf8' }, markLine: { symbol: 'none', silent: true, data: zeroLine } },
            { id: seriesKeys.right, name: 'Current Value', type: 'line', yAxisIndex: 1, animation: true, animationThreshold: 10000000, progressive: 0, animationDuration: 770, animationEasing: 'linear', connectNulls: false, data: series.map(p => p.is_annualized !== false ? p.xirr : null), showSymbol: false, lineStyle: { width: 2.5, color: '#fb923c' }, itemStyle: { color: '#fb923c' } },
        ] : [{ id: seriesKeys.right, name: 'Current Value', type: 'line', yAxisIndex: 1, animation: true, animationThreshold: 10000000, progressive: 0, animationDuration: 770, animationEasing: 'linear', data: rightData, showSymbol: false, lineStyle: { width: 2.5, color: chartRightMetric === 'xirr' && hasSimpleSeg ? '#38bdf8' : rightColor }, itemStyle: { color: chartRightMetric === 'xirr' && hasSimpleSeg ? '#38bdf8' : rightColor }, markLine: { symbol: 'none', silent: true, data: zeroLine } }])),
        ...(!emptyTx && txBubbleSpec?.data?.length ? [{ id: seriesKeys.tx, name: 'Tx Volume', type: 'scatter', yAxisIndex: txBubbleSpec.yAxisIndex, z: 5, animation: true, animationThreshold: 10000000, animationDuration: 300, animationEasing: 'backOut', animationDelay: (idx) => txBubbleSpec.data[idx]?.appearDelay || 0, animationDurationUpdate: 600, animationEasingUpdate: 'cubicOut', progressive: 0, markLine: { symbol: 'none', silent: true, data: bubbleZeroLine }, data: txBubbleSpec.data }] : []),
    ];
}

function bubbleBullseyeColor(dir, mixed) {
    const [glow, ring] = mixed
        ? ['rgba(250, 204, 21, 0.95)', 'rgba(250, 204, 21, 0.24)']
        : dir === 'buy'
            ? ['rgba(56, 189, 248, 0.95)', 'rgba(56, 189, 248, 0.22)']
            : ['rgba(244, 114, 182, 0.95)', 'rgba(244, 114, 182, 0.24)'];
    if (typeof echarts !== 'undefined' && echarts.graphic?.RadialGradient) {
        return new echarts.graphic.RadialGradient(0.5, 0.5, 0.5, [
            { offset: 0, color: '#ffffff' },
            { offset: 0.045, color: '#ffffff' },
            { offset: 0.075, color: glow },
            { offset: 0.095, color: ring },
            { offset: 1, color: ring },
        ]);
    }
    return ring;
}

export function resolveBubbleAnchorSeries(series, rightMetric, vis) {
    const rightVal = (p) => ({ pnl: p.profit_loss, xirr: p.xirr, abs_pct: p.absolute_gain_pct, multiple: p.wealthMultiple, drawdown: p.drawdownPct }[rightMetric] ?? p.current_value);
    if ((rightMetric === 'portfolio' || rightMetric === 'portfolio_tax') && vis['Invested Amount'] !== false) {
        const useTax = rightMetric === 'portfolio_tax';
        return { yAxisIndex: 1, allHidden: false, yVals: series.map(p => useTax ? (p.tax_cost_basis ?? p.invested_amount) : p.invested_amount) };
    }
    if (vis['Current Value'] !== false) {
        return { yAxisIndex: 1, allHidden: false, yVals: series.map(rightVal) };
    }
    if (vis['Period Change'] !== false) {
        return { yAxisIndex: 0, allHidden: false, yVals: series.map(() => 0) };
    }
    return { yAxisIndex: 1, allHidden: true, yVals: series.map(() => 0) };
}

function handleLegendSeriesToggle(toggledName, isNowVisible) {
    const emptyInvested = isNowVisible && toggledName === 'Invested Amount';
    const emptyRight = isNowVisible && toggledName === 'Current Value';
    const emptyBar = isNowVisible && toggledName === 'Period Change';
    const isPortMode = chartRightMetric === 'portfolio' || chartRightMetric === 'portfolio_tax';
    const emptyTx = isNowVisible && chartOverlays.tx && (toggledName === 'Invested Amount' || (toggledName === 'Current Value' && (!isPortMode || visibleSeries['Invested Amount'] === false)));
    const lineSweepMs = (emptyInvested || emptyRight) ? 770 : 0;
    const txBubbleSpec = chartOverlays.tx ? build3dBubbleSeries(currentSeries, lineSweepMs) : null;
    const bubbleZeroLine = txBubbleSpec?.allHidden ? [{ yAxis: 0, lineStyle: { color: '#64748b', type: 'dashed', width: 1 }, label: { show: false } }] : [];
    const fyLines = chartOverlays.fy ? currentSeries.reduce((acc, p, idx) => (idx > 0 && p.fy !== currentSeries[idx - 1].fy ? [...acc, { xAxis: idx, name: `FY ${p.fy}`, label: { formatter: `FY ${p.fy}`, color: '#94a3b8', fontSize: 9 } }] : acc), []) : [];
    const zeroLine = ['pnl', 'xirr', 'abs_pct', 'drawdown'].includes(chartRightMetric) ? [{ yAxis: 0, lineStyle: { color: '#64748b', type: 'dashed', width: 1 }, label: { show: false } }] : [];
    const yAxis = [{}, { min: txBubbleSpec?.allHidden ? -100 : null, max: txBubbleSpec?.allHidden ? 100 : null }];
    if (emptyInvested || emptyRight || emptyBar || emptyTx) {
        chartInstance.setOption({ yAxis, series: buildComboSeriesList(currentSeries, { fyLines, zeroLine, txBubbleSpec, bubbleZeroLine, emptyBar, emptyRight, emptyTx, emptyInvested }) }, { replaceMerge: ['series'] });
        requestAnimationFrame(() => {
            if (!chartInstance || chartViewMode !== 'combo') return;
            chartInstance.setOption({ yAxis, series: buildComboSeriesList(currentSeries, { fyLines, zeroLine, txBubbleSpec, bubbleZeroLine }) }, { replaceMerge: ['series'] });
        });
    } else {
        chartInstance.setOption({ yAxis, series: buildComboSeriesList(currentSeries, { fyLines, zeroLine, txBubbleSpec, bubbleZeroLine }) }, { replaceMerge: ['series'] });
    }
}

function syncBubbleSeriesOption(animate) {
    const { yAxisIndex, allHidden, data } = build3dBubbleSeries(currentSeries, 0);
    const zLine = allHidden ? [{ yAxis: 0, lineStyle: { color: '#64748b', type: 'dashed', width: 1 }, label: { show: false } }] : [];
    chartInstance.setOption({
        yAxis: [{}, { min: allHidden ? -100 : null, max: allHidden ? 100 : null }],
        series: [{ id: seriesKeys.tx, name: 'Tx Volume', yAxisIndex, animation: animate, animationThreshold: 100000, animationDurationUpdate: animate ? 600 : 0, animationEasingUpdate: 'cubicOut', markLine: { symbol: 'none', silent: true, data: zLine }, data }],
    });
}

function build3dBubbleSeries(series, lineSweepMs = 0) {
    const { yAxisIndex, allHidden, yVals } = resolveBubbleAnchorSeries(series, chartRightMetric, visibleSeries);
    const plotW = Math.max((chartInstance?.getWidth() || 600) - 86, 160);
    const [sIdx, eIdx] = currentZoomRange;
    const buckets = buildVolumeBubbleBuckets(series, yVals, { sIdx, eIdx, plotWidth: plotW, mode: txBubbleMode });
    const maxVal = buckets.reduce((m, b) => Math.max(m, b.value), 1);
    const span = Math.max(1, eIdx - sIdx);
    const data = buckets.map((b, i) => ({
        id: `${b.kind}_${b.startDate}_${i}`,
        appearDelay: lineSweepMs > 0 ? Math.round(Math.max(0, Math.min(1, (b.idx - sIdx) / span)) * lineSweepMs) : 0,
        value: Array.of(b.idx, b.y, b.value),
        bucket: b,
        symbolSize: Math.round(14 + Math.sqrt(b.value / maxVal) * 28),
        itemStyle: { color: bubbleBullseyeColor(b.dir, b.mixed), borderWidth: 0 }
    }));
    return { yAxisIndex, allHidden, data };
}

