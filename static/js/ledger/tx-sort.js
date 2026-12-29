export const TX_SORT_METRICS = [
    { value: 'date', label: 'Sort: Date' },
    { value: 'amount', label: 'Sort: Amount ₹ (Gross)' },
    { value: 'net', label: 'Sort: After-Tax / Net ₹' },
    { value: 'units', label: 'Sort: Units' },
    { value: 'nav', label: 'Sort: NAV ₹' },
    { value: 'fees', label: 'Sort: Stamp + STT ₹' },
    { value: 'stamp', label: 'Sort: Stamp Duty ₹' },
    { value: 'stt', label: 'Sort: STT ₹' },
    { value: 'fund', label: 'Sort: Fund Name' },
    { value: 'type', label: 'Sort: Tx Type' },
    { value: 'amc', label: 'Sort: AMC' },
    { value: 'folio', label: 'Sort: Folio Number' },
    { value: 'isin', label: 'Sort: ISIN' },
];

export const ALPHA_TX_METRICS = new Set(['fund', 'type', 'amc', 'folio', 'isin']);

export function sortTxItems(items, metric, dir) {
    const sign = dir === 'asc' ? 1 : -1;
    return items.slice().sort((a, b) => {
        if (metric === 'date') return sign * (a.tx_date.localeCompare(b.tx_date) || (a.id - b.id));
        if (metric === 'fund') return sign * a.fund_name.localeCompare(b.fund_name);
        if (metric === 'type') return sign * a.tx_type.localeCompare(b.tx_type);
        if (metric === 'amc') return sign * (a.amc_name || '').localeCompare(b.amc_name || '');
        if (metric === 'folio') return sign * a.folio_no.localeCompare(b.folio_no);
        if (metric === 'isin') return sign * a.isin.localeCompare(b.isin);
        const val = (t) => ({
            amount: Math.abs(t.gross_amount),
            net: Math.abs(t.net_amount),
            units: Math.abs(t.units),
            nav: t.nav,
            fees: (t.stamp_duty || 0) + (t.stt || 0),
            stamp: t.stamp_duty || 0,
            stt: t.stt || 0,
        }[metric] ?? 0);
        return sign * (val(a) - val(b));
    });
}
import { detectFundHouse } from '../overview/index.js';

export function sortTxGroups(groups, metric, dir) {
    const sign = dir === 'asc' ? 1 : -1;
    return groups.slice().sort((a, b) => {
        if (metric === 'date') return sign * a.latestDate.localeCompare(b.latestDate);
        if (metric === 'fund') return sign * a.fund_name.localeCompare(b.fund_name);
        if (metric === 'type') return sign * (a.items[0]?.tx_type || '').localeCompare(b.items[0]?.tx_type || '');
        if (metric === 'amc') return sign * (a.amc || '').localeCompare(b.amc || '');
        if (metric === 'folio') return sign * a.folio.localeCompare(b.folio);
        if (metric === 'isin') return sign * a.isin.localeCompare(b.isin);
        const val = (g) => ({
            amount: g.inAmt + g.outAmt, net: Math.max(0, g.totalGross - g.totalFees), units: Math.abs(g.netUnits),
            nav: g.items[0]?.nav || 0, fees: g.totalFees, stamp: g.totalStamp, stt: g.totalStt,
        }[metric] ?? 0);
        return sign * (val(a) - val(b));
    });
}

export function buildAmcTxGroups(sortedFundGroups, metric, dir) {
    const amcMap = new Map();
    for (const fg of sortedFundGroups) {
        const amc = detectFundHouse(fg.fund_name);
        if (!amcMap.has(amc)) {
            amcMap.set(amc, { amc, funds: [], inAmt: 0, outAmt: 0, netUnits: 0, totalGross: 0, totalFees: 0, latestDate: fg.latestDate });
        }
        const a = amcMap.get(amc);
        a.funds.push(fg);
        a.inAmt += fg.inAmt;
        a.outAmt += fg.outAmt;
        a.netUnits += fg.netUnits;
        a.totalGross += fg.totalGross;
        a.totalFees += fg.totalFees;
        if (fg.latestDate > a.latestDate) a.latestDate = fg.latestDate;
    }
    const sign = dir === 'asc' ? 1 : -1;
    return Array.from(amcMap.values()).sort((a, b) => {
        if (['fund', 'type', 'amc', 'folio', 'isin'].includes(metric)) return sign * a.amc.localeCompare(b.amc);
        if (metric === 'date') return sign * a.latestDate.localeCompare(b.latestDate);
        const val = (x) => ({ amount: x.inAmt + x.outAmt, net: Math.max(0, x.totalGross - x.totalFees), units: Math.abs(x.netUnits), fees: x.totalFees }[metric] ?? (x.inAmt + x.outAmt));
        return sign * (val(a) - val(b));
    });
}
