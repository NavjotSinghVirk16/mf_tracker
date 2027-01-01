export const SORT_METRICS = [
    { value: 'xirr', label: 'Sort: XIRR' },
    { value: 'value', label: 'Sort: Current Value' },
    { value: 'invested', label: 'Sort: Net Invested' },
    { value: 'gain', label: 'Sort: Unrealised Gain ₹' },
    { value: 'gain_pct', label: 'Sort: Return %' },
    { value: 'realised', label: 'Sort: Realised Gain ₹' },
    { value: 'today', label: 'Sort: 1D Change ₹' },
    { value: 'name', label: 'Sort: Fund Name' },
    { value: 'amc', label: 'Sort: AMC / Fund House' },
    { value: 'isin', label: 'Sort: ISIN' },
    { value: 'folio', label: 'Sort: Folio Number' },
];

export function detectFundHouse(fundName, canonicalAmc = '') {
    const amcClean = (canonicalAmc || '').trim();
    if (amcClean) return amcClean.replace(/\s+Mutual\s+Fund$/i, '').trim() || amcClean;
    const clean = (fundName || '').trim();
    const multiWord = [
        'Aditya Birla Sun Life', 'Parag Parikh', 'Motilal Oswal', 'Mirae Asset',
        'Nippon India', 'Kotak Mahindra', 'Tata', 'SBI', 'HDFC', 'ICICI Prudential',
        'Axis', 'UTI', 'DSP', 'Bandhan', 'Canara Robeco', 'Edelweiss', 'Franklin',
        'HSBC', 'Invesco', 'JM Financial', 'LIC MF', 'Mahindra Manulife', 'PGIM India',
        'Quant', 'Sundaram', 'Union', 'WhiteOak', '360 ONE', 'Bajaj Finserv', 'Zerodha'
    ];
    const lower = clean.toLowerCase();
    for (const amc of multiWord) {
        if (lower.startsWith(amc.toLowerCase())) return amc;
    }
    return clean.split(/\s+/)[0] || 'Other';
}

export function detectPlanType(fundName) {
    const lower = (fundName || '').toLowerCase();
    if (lower.includes('direct')) return 'Direct';
    if (lower.includes('regular')) return 'Regular';
    return 'Other';
}

export function extractUniqueFundHouses(funds) {
    const set = new Set();
    funds.forEach(f => set.add(detectFundHouse(f.fund_name, f.amc_name)));
    return Array.from(set).sort((a, b) => a.localeCompare(b));
}

export function applySortAndFilter(rawList, { search, sortMetric, sortDir, filterBy, xirrOp, xirrVal }) {
    let list = rawList.slice();
    const q = (search || '').trim().toLowerCase();
    if (q) {
        list = list.filter(f =>
            f.fund_name.toLowerCase().includes(q) ||
            f.folio.toLowerCase().includes(q) ||
            f.isin.toLowerCase().includes(q)
        );
    }

    if (filterBy && filterBy !== 'all') {
        if (filterBy.startsWith('cat:')) {
            const cat = filterBy.slice(4);
            list = list.filter(f => f.category === cat);
        } else if (filterBy.startsWith('plan:')) {
            const plan = filterBy.slice(5);
            list = list.filter(f => detectPlanType(f.fund_name) === plan);
        } else if (filterBy.startsWith('amc:')) {
            const amc = filterBy.slice(4);
            list = list.filter(f => detectFundHouse(f.fund_name, f.amc_name) === amc);
        } else if (filterBy === 'perf:profit') {
            list = list.filter(f => (f.is_active ? f.unrealised_gain : f.realised_gain) > 0);
        } else if (filterBy === 'perf:loss') {
            list = list.filter(f => (f.is_active ? f.unrealised_gain : f.realised_gain) < 0);
        } else if (filterBy === 'perf:today_gain') {
            list = list.filter(f => f.todays_gain > 0);
        } else if (filterBy === 'perf:today_loss') {
            list = list.filter(f => f.todays_gain < 0);
        } else if (filterBy === 'perf:custom_xirr' && Number.isFinite(xirrVal)) {
            list = list.filter(f => xirrOp === 'lt' ? f.xirr < xirrVal : f.xirr >= xirrVal);
        } else if (filterBy.startsWith('top:')) {
            const [, metric, nStr] = filterBy.split(':');
            const n = Number(nStr) || 5;
            const metricFn = metric === 'value' ? (x => x.current_value)
                : metric === 'invested' ? (x => x.amount_invested)
                : (x => (x.is_active ? x.unrealised_gain : x.realised_gain));
            list.sort((a, b) => metricFn(b) - metricFn(a));
            list = list.slice(0, n);
        }
    }

    const metric = sortMetric || 'xirr';
    const dir = sortDir === 'asc' ? 1 : -1;
    list.sort((a, b) => {
        if (metric === 'name') return dir * a.fund_name.localeCompare(b.fund_name);
        if (metric === 'amc') return dir * detectFundHouse(a.fund_name, a.amc_name).localeCompare(detectFundHouse(b.fund_name, b.amc_name)) || a.fund_name.localeCompare(b.fund_name);
        if (metric === 'isin') return dir * a.isin.localeCompare(b.isin);
        if (metric === 'folio') return dir * a.folio.localeCompare(b.folio);
        const valOf = (x) => ({
            xirr: x.xirr, value: x.current_value, invested: x.amount_invested,
            gain: x.is_active ? x.unrealised_gain : x.realised_gain,
            gain_pct: x.unrealised_gain_pct, realised: x.realised_gain, today: x.todays_gain,
        }[metric] ?? x.xirr);
        return dir * (valOf(a) - valOf(b));
    });
    return list;
}

export function groupHoldingsByAmc(sortedList, { sortMetric, sortDir }) {
    const groups = new Map();
    for (const f of sortedList) {
        const amc = detectFundHouse(f.fund_name, f.amc_name);
        if (!groups.has(amc)) {
            groups.set(amc, { amc, funds: [], invested: 0, value: 0, gain: 0, realised: 0, today: 0, weightedXirr: 0, weightSum: 0 });
        }
        const g = groups.get(amc);
        g.funds.push(f);
        g.invested += f.amount_invested;
        g.value += f.current_value;
        g.gain += f.is_active ? f.unrealised_gain : f.realised_gain;
        g.realised += f.realised_gain;
        g.today += f.todays_gain;
        const w = f.is_active ? Math.max(f.amount_invested, 1) : 1;
        g.weightedXirr += f.xirr * w;
        g.weightSum += w;
    }
    const arr = Array.from(groups.values()).map(g => ({ ...g, avgXirr: g.weightSum > 0 ? g.weightedXirr / g.weightSum : 0 }));
    const metric = sortMetric || 'xirr';
    const dir = sortDir === 'asc' ? 1 : -1;
    arr.sort((a, b) => {
        if (['name', 'amc', 'isin', 'folio'].includes(metric)) return dir * a.amc.localeCompare(b.amc);
        const valOf = (g) => ({ xirr: g.avgXirr, value: g.value, invested: g.invested, gain: g.gain, gain_pct: g.invested > 0 ? (g.gain / g.invested) * 100 : 0, realised: g.realised, today: g.today }[metric] ?? g.avgXirr);
        return dir * (valOf(a) - valOf(b));
    });
    return arr;
}
