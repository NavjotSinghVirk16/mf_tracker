import { apiFetch, fmtINR, inrCompact, signClass, escHtml } from './api.js';

let chartInstance = null;
let chartPeriod = 'ALL';
let selectedIsins = new Set();

export function resizeChart() {
    if (chartInstance) chartInstance.resize();
}

export function setChartPeriod(p) {
    chartPeriod = p;
    document.querySelectorAll('.period-btn').forEach(b => {
        b.className = b.dataset.period === p
            ? 'period-btn px-2.5 py-1 rounded-lg text-xs font-medium bg-blue-600 text-white'
            : 'period-btn px-2.5 py-1 rounded-lg text-xs font-medium text-slate-400';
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

export async function loadChartData() {
    const params = new URLSearchParams();
    if (chartPeriod && chartPeriod !== 'ALL') params.set('period', chartPeriod);
    const interval = document.getElementById('chartInterval').value;
    if (interval) params.set('interval', interval);
    const cat = document.getElementById('chartCategory').value;
    if (cat) params.set('category', cat);
    const activeOnly = document.getElementById('chartStatus').value;
    if (activeOnly) params.set('active_only', activeOnly);
    if (selectedIsins.size > 0) params.set('isin', Array.from(selectedIsins).join(','));

    const res = await apiFetch(`/api/portfolio-history?${params.toString()}`);
    if (!res.ok) return;
    const data = await res.json();

    document.getElementById('chartUpdateBadge').textContent = data.summary.update_status;
    document.getElementById('chInvested').textContent = fmtINR(data.summary.ending_invested);
    document.getElementById('chValue').textContent = fmtINR(data.summary.ending_value);
    const pnlEl = document.getElementById('chPnl');
    pnlEl.textContent = `${fmtINR(data.summary.ending_profit_loss)} (${data.summary.ending_absolute_gain_pct.toFixed(1)}%)`;
    pnlEl.className = `font-bold ${signClass(data.summary.ending_profit_loss)}`;
    document.getElementById('chXirr').textContent = `${data.summary.ending_xirr.toFixed(2)}%`;

    const uniqueFunds = new Map();
    data.available_funds.forEach(f => { if (!uniqueFunds.has(f.isin)) uniqueFunds.set(f.isin, f); });
    document.getElementById('chartFundChips').innerHTML = Array.from(uniqueFunds.values()).map(f => {
        const active = selectedIsins.has(f.isin);
        const shortName = f.fund_name.split('-')[0].trim();
        return `<button onclick="toggleChartFund('${escHtml(f.isin)}')" title="${escHtml(f.fund_name)}"
          class="max-w-full truncate px-2.5 py-1 rounded-full text-[11px] border transition ${active
                ? 'bg-blue-600/25 border-blue-500 text-blue-300 font-semibold'
                : 'bg-bg border-border text-slate-400 hover:text-white'
            }">${escHtml(shortName)}</button>`;
    }).join('');

    renderComboChart(data.series);
}

function renderComboChart(series) {
    const dom = document.getElementById('performanceChart');
    if (!chartInstance) {
        chartInstance = echarts.init(dom, 'dark');
        window.addEventListener('resize', resizeChart);
    }

    const dates = series.map(p => `${p.date} (${p.quarter})`);
    const shortDates = series.map(p => p.date);
    const invested = series.map(p => p.invested_amount);
    const values = series.map(p => p.current_value);
    const dailyChg = series.map(p => ({
        value: p.daily_change,
        itemStyle: { color: p.daily_change >= 0 ? '#4ade80' : '#f87171' }
    }));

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
                  <div>Period Change: <b style="color:${pt.daily_change >= 0 ? '#4ade80' : '#f87171'}">${fmtINR(pt.daily_change)}</b></div>
                  <div>Rolling XIRR: <b>${pt.xirr.toFixed(2)}%</b></div>
                `;
            }
        },
        legend: { top: 0, textStyle: { color: '#cbd5e1', fontSize: 11 }, data: ['Daily Change', 'Invested Amount', 'Current Value'] },
        grid: { left: 54, right: 56, top: 38, bottom: 72 },
        xAxis: { type: 'category', data: shortDates, axisLabel: { color: '#94a3b8', fontSize: 10 } },
        yAxis: [
            { type: 'value', name: 'Daily Δ', nameTextStyle: { color: '#94a3b8', fontSize: 10 }, axisLabel: { color: '#94a3b8', fontSize: 10, formatter: v => inrCompact.format(v) }, splitLine: { lineStyle: { color: '#262b38' } } },
            { type: 'value', name: 'Portfolio', nameTextStyle: { color: '#94a3b8', fontSize: 10 }, axisLabel: { color: '#94a3b8', fontSize: 10, formatter: v => inrCompact.format(v) }, splitLine: { show: false } }
        ],
        dataZoom: [
            { type: 'inside', start: 0, end: 100 },
            { type: 'slider', height: 28, bottom: 8, borderColor: '#2a2f3d', fillerColor: 'rgba(59,130,246,0.22)', textStyle: { color: '#94a3b8', fontSize: 10 }, labelFormatter: idx => dates[idx] || '' }
        ],
        series: [
            { name: 'Daily Change', type: 'bar', yAxisIndex: 0, data: dailyChg, barMaxWidth: 8 },
            { name: 'Invested Amount', type: 'line', yAxisIndex: 1, data: invested, showSymbol: false, lineStyle: { width: 2, color: '#3b82f6' }, itemStyle: { color: '#3b82f6' } },
            { name: 'Current Value', type: 'line', yAxisIndex: 1, data: values, showSymbol: false, lineStyle: { width: 2.5, color: '#facc15' }, itemStyle: { color: '#facc15' } }
        ]
    }, true);
}

