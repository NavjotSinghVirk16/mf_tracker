import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
globalThis.sessionStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };

const { detectFundHouse, detectPlanType, applySortAndFilter, groupHoldingsByAmc } = await import('../static/js/overview/index.js');
const { sortTxItems, buildAmcTxGroups } = await import('../static/js/ledger/index.js');
const { computeWindowSummary, aggregateSeriesByInterval, enrichSeriesAnalytics, estimateQuadraticTrendCagr, resolveBubbleAnchorSeries } = await import('../static/js/chart/index.js');
const { buildCycloneModel } = await import('../static/js/chart/index.js');
const { formatBytes, formatUtcToLocal, formatServerWallClockToLocal, formatIsoToDdMmmYyyy, escHtml } = await import('../static/js/core/index.js');

test('holdings-filter: AMC detection, sorting, custom XIRR & AMC grouping', () => {
    assert.equal(detectFundHouse('Aditya Birla Sun Life Frontline Equity'), 'Aditya Birla Sun Life');
    assert.equal(detectFundHouse('Parag Parikh Flexi Cap Fund - Direct Plan'), 'Parag Parikh');
    assert.equal(detectPlanType('HDFC Mid Cap Direct Growth'), 'Direct');

    const funds = [
        { fund_name: 'Parag Parikh Flexi Cap Direct', folio: '1', isin: 'I1', category: 'Equity', is_active: true, current_value: 20000, amount_invested: 10000, unrealised_gain: 10000, unrealised_gain_pct: 100, realised_gain: 0, todays_gain: 150, xirr: 22.5 },
        { fund_name: 'Parag Parikh Liquid Direct', folio: '1', isin: 'I2', category: 'Debt', is_active: true, current_value: 5000, amount_invested: 4800, unrealised_gain: 200, unrealised_gain_pct: 4.1, realised_gain: 0, todays_gain: 2, xirr: 6.8 },
        { fund_name: 'HDFC Small Cap Regular', folio: '2', isin: 'I3', category: 'Equity', is_active: true, current_value: 8000, amount_invested: 9000, unrealised_gain: -1000, unrealised_gain_pct: -11.1, realised_gain: 0, todays_gain: -40, xirr: -8.2 },
    ];

    const highXirr = applySortAndFilter(funds, { sortMetric: 'xirr', sortDir: 'desc', filterBy: 'perf:custom_xirr', xirrOp: 'gte', xirrVal: 15 });
    assert.equal(highXirr.length, 1);
    assert.equal(highXirr[0].isin, 'I1');

    const grouped = groupHoldingsByAmc(funds, { sortMetric: 'value', sortDir: 'desc' });
    assert.equal(grouped[0].amc, 'Parag Parikh');
    assert.equal(grouped[0].value, 25000);
});

test('window-metrics & tx-sort: quarterly aggregation, windowed XIRR & tx sorting', () => {
    const series = [
        { date: '2026-01-10', invested_amount: 10000, current_value: 10000, profit_loss: 0 },
        { date: '2026-02-15', invested_amount: 10000, current_value: 10600, profit_loss: 600 },
        { date: '2026-04-20', invested_amount: 15000, current_value: 16200, profit_loss: 1200 },
    ];
    const q = aggregateSeriesByInterval(series, 'quarterly');
    assert.equal(q.length, 2);
    assert.equal(q[1].daily_change, 600);
    const enriched = enrichSeriesAnalytics([{ date: '2026-01-01', invested_amount: 10000, current_value: 12000, daily_cashflow: -10000 }, { date: '2026-07-01', invested_amount: 10000, current_value: 10800, daily_cashflow: 0 }], 12);
    assert.equal(Math.round(enriched[1].drawdownPct), -10);
    assert.equal(enriched[0].wealthMultiple, 1.2);
    const trendRate = estimateQuadraticTrendCagr([
        { date: '2024-01-01', invested_amount: 10000, current_value: 10000 },
        { date: '2025-01-01', invested_amount: 10000, current_value: 11500 },
        { date: '2026-01-01', invested_amount: 10000, current_value: 13225 },
    ]);
    assert.equal(trendRate, 15);

    const cycAll = buildCycloneModel([{ date: '2025-05-10', fy: '2025-26', quarter: '2025 Q2', current_value: 10500, profit_loss: 500, absolute_gain_pct: 5, daily_change: 500, daily_change_pct: 5, daily_cashflow: -10000, xirr: 12 }], 'ALL', 'delta_inr', []);
    assert.equal(cycAll.angles.length, 12);
    assert.deepEqual(cycAll.rings, ['FY 2025-26']);
    const cyc1D = buildCycloneModel([], '1D', 'delta_inr', [{ isin: 'I1', fund_name: 'PPFAS Flexi', current_value: 10000, amount_invested: 8000, unrealised_gain: 2000, unrealised_gain_pct: 25, todays_gain: 120, xirr: 18 }]);
    assert.equal(cyc1D.cells.length, 2);

    const bPts = [{ invested_amount: 100, current_value: 150, profit_loss: 50, xirr: 18, absolute_gain_pct: 50, wealthMultiple: 1.5, drawdownPct: -2 }];
    assert.deepEqual(resolveBubbleAnchorSeries(bPts, 'portfolio', { 'Invested Amount': true, 'Current Value': true, 'Period Change': true }), { yAxisIndex: 1, allHidden: false, yVals: [100] });
    assert.deepEqual(resolveBubbleAnchorSeries(bPts, 'portfolio', { 'Invested Amount': false, 'Current Value': true, 'Period Change': true }), { yAxisIndex: 1, allHidden: false, yVals: [150] });
    assert.deepEqual(resolveBubbleAnchorSeries(bPts, 'pnl', { 'Invested Amount': true, 'Current Value': true, 'Period Change': true }), { yAxisIndex: 1, allHidden: false, yVals: [50] });
    assert.deepEqual(resolveBubbleAnchorSeries(bPts, 'portfolio', { 'Invested Amount': false, 'Current Value': false, 'Period Change': true }), { yAxisIndex: 0, allHidden: false, yVals: [0] });
    assert.deepEqual(resolveBubbleAnchorSeries(bPts, 'portfolio', { 'Invested Amount': false, 'Current Value': false, 'Period Change': false }), { yAxisIndex: 1, allHidden: true, yVals: [0] });

    const winKeep = computeWindowSummary(series, { short_horizon_return_mode: 'simple_under_1y', zoom_return_mode: 'keep_portfolio_mode' }, 0, 2, false);
    assert.equal(winKeep.invested, 5000);
    assert.equal(winKeep.pnl, 1200);
    assert.equal(winKeep.isAnnualized, true);
    assert.ok(winKeep.xirr > 0);

    const winSimple = computeWindowSummary(series, { short_horizon_return_mode: 'simple_under_1y', zoom_return_mode: 'apply_window_threshold' }, 0, 2, false);
    assert.equal(winSimple.isAnnualized, false);

    const txs = [
        { id: 1, fund_name: 'HDFC Flexi', amc_name: 'HDFC', folio_no: '1', isin: 'I1', tx_date: '2026-01-01', tx_type: 'SIP', net_amount: 5000, gross_amount: 5000, units: 50, nav: 100, stamp_duty: 0.25, stt: 0 },
        { id: 2, fund_name: 'SBI Small', amc_name: 'SBI', folio_no: '2', isin: 'I2', tx_date: '2026-02-01', tx_type: 'Redemption', net_amount: -8000, gross_amount: -8001, units: -40, nav: 200, stamp_duty: 0, stt: 1 },
    ];
    assert.equal(sortTxItems(txs, 'amount', 'desc')[0].id, 2);
    assert.equal(buildAmcTxGroups([{ fund_name: 'HDFC Flexi', inAmt: 5000, outAmt: 0, netUnits: 50, totalGross: 5000, totalFees: 0.25, latestDate: '2026-01-01' }], 'date', 'desc')[0].amc, 'HDFC');

    assert.equal(formatBytes(1536), '1.5 KB');
    assert.match(formatIsoToDdMmmYyyy('2027-01-01T23:59:00+05:30'), /^\d{2}-[A-Za-z]{3}-\d{4}(?:\s+\S+)?$/);
    assert.equal(escHtml('<script>'), '&lt;script&gt;');
    assert.ok(formatUtcToLocal('2026-12-26 03:41:00').length > 5);
    assert.ok(formatServerWallClockToLocal(8, 0, 'Asia/Kolkata').length > 3);
});

test('fund-deltas: 1W & 1M cashflow-neutral delta calculation and KPI rotation', async () => {
    const domMap = new Map();
    const kpiEl = { innerHTML: '', className: '' };
    domMap.set('kpiToday', kpiEl);
    globalThis.document = {
        getElementById: (id) => domMap.get(id) || null,
        querySelectorAll: () => [],
    };
    globalThis.fetch = async (url) => {
        const isFund = url.includes('isin=INF879O01027');
        const series = isFund
            ? [
                { date: '2026-11-26', invested_amount: 10000, current_value: 10000 },
                { date: '2026-12-19', invested_amount: 15000, current_value: 15500 },
                { date: '2026-12-26', invested_amount: 15000, current_value: 16275 },
              ]
            : [
                { date: '2026-11-26', invested_amount: 20000, current_value: 20000 },
                { date: '2026-12-19', invested_amount: 20000, current_value: 21000 },
                { date: '2026-12-26', invested_amount: 20000, current_value: 22000 },
              ];
        return { ok: true, status: 200, json: async () => ({ series }) };
    };

    const overviewSec = { classList: { contains: () => false } };
    domMap.set('section-overview', overviewSec);
    const { clearFundDeltaCache, hydrateFundDeltas, getFundDeltas, startKpiDeltaRotator, cycleKpiDelta } = await import('../static/js/overview/index.js');
    clearFundDeltaCache();
    let hydratedCalls = 0;
    await hydrateFundDeltas([{ isin: 'INF879O01027', is_active: true }], () => { hydratedCalls++; });
    assert.equal(hydratedCalls, 1);

    const d = getFundDeltas('INF879O01027');
    assert.equal(Math.round(d.w1.gain), 775);
    assert.equal(Math.round(d.w1.pct), 5);
    assert.equal(Math.round(d.m1.gain), 1275);

    clearFundDeltaCache();
    assert.deepEqual(getFundDeltas('INF879O01027'), { w1: null, m1: null });

    await startKpiDeltaRotator(120.75, 0.55);
    assert.ok(kpiEl.innerHTML.includes('1D: ₹121 (0.55%)'));
    cycleKpiDelta();
    assert.ok(kpiEl.innerHTML.includes('1W: ₹1,000'));
    cycleKpiDelta();
    assert.ok(kpiEl.innerHTML.includes('1M: ₹2,000'));
});

test('pingpong-scroll: alternate bounce & reset jump-back behavior', async () => {
    let nowMs = 0;
    const rafQueue = [];
    globalThis.performance = { now: () => nowMs };
    globalThis.requestAnimationFrame = (cb) => { rafQueue.push(cb); return rafQueue.length; };

    const makeMockEl = (mode, scrollWidth, clientWidth) => ({
        isConnected: true,
        offsetParent: {},
        scrollWidth,
        clientWidth,
        scrollLeft: 0,
        style: {},
        getAttribute: (k) => (k === 'data-pingpong' ? mode : null),
        addEventListener: () => {},
    });

    const altEl = makeMockEl('alternate', 300, 100);
    const resetEl = makeMockEl('reset', 300, 100);
    const wiggleEl = makeMockEl('wiggle', 300, 100);
    const { scanPingPongElements } = await import('../static/js/core/index.js');
    scanPingPongElements({ querySelectorAll: () => [altEl, resetEl, wiggleEl] });
    assert.equal(wiggleEl.scrollLeft, 0);

    const pump = (stepMs, count) => {
        for (let i = 0; i < count; i++) {
            nowMs += stepMs;
            const batch = rafQueue.splice(0, rafQueue.length);
            batch.forEach((fn) => fn(nowMs));
        }
    };

    pump(100, 60); // advance past initial 1500ms hold and pan to max (200)
    assert.equal(altEl.scrollLeft, 200);
    assert.equal(resetEl.scrollLeft, 200);

    pump(100, 26); // past 2500ms reset pause -> resetEl jumps to 0, altEl reverses
    assert.equal(resetEl.scrollLeft, 0);
    assert.ok(altEl.scrollLeft < 200);
});

test.after(() => process.exit(0));
