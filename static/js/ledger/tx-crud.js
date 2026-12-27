import { apiFetch, escHtml } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';

let cachedRowsRef = [];

export function setTxCrudRows(rows) {
    cachedRowsRef = Array.isArray(rows) ? rows : [];
}

export function closeTxModal() {
    document.getElementById('txEditorModal')?.classList.add('hidden');
}

export function syncTxGrossFromUnitsNav() {
    const u = Math.abs(parseFloat(document.getElementById('txInUnits')?.value) || 0);
    const n = Math.abs(parseFloat(document.getElementById('txInNav')?.value) || 0);
    const gEl = document.getElementById('txInGross');
    if (gEl && u > 0 && n > 0) gEl.value = (u * n).toFixed(2);
}

export function applyTxFundPreset(val) {
    if (!val) return;
    const [folio, isin] = val.split('|');
    const found = cachedRowsRef.find(r => r.folio_no === folio && r.isin === isin);
    if (!found) return;
    document.getElementById('txInFund').value = found.fund_name;
    document.getElementById('txInIsin').value = found.isin;
    document.getElementById('txInFolio').value = found.folio_no;
    document.getElementById('txInAmc').value = found.amc_name || '';
    document.getElementById('txInCat').value = found.category || 'Equity';
}
export function openTxModal(txId = null) {
    const modal = document.getElementById('txEditorModal');
    if (!modal) return;
    document.getElementById('txModalErr')?.classList.add('hidden');

    const seen = new Map();
    cachedRowsRef.forEach(r => { const k = `${r.folio_no}|${r.isin}`; if (!seen.has(k)) seen.set(k, r); });
    document.getElementById('txFundPreset').innerHTML = `<option value="">-- Select existing fund or enter manually --</option>` +
        Array.from(seen.entries()).map(([k, r]) => `<option value="${escHtml(k)}">${escHtml(r.fund_name)} (${escHtml(r.folio_no)})</option>`).join('');

    const existing = txId ? cachedRowsRef.find(r => r.id === txId) : null;
    document.getElementById('txEditId').value = existing ? String(existing.id) : '';
    document.getElementById('txModalTitle').textContent = existing ? 'Edit Transaction' : 'Add Manual Transaction';
    document.getElementById('txInFund').value = existing ? existing.fund_name : '';
    document.getElementById('txInIsin').value = existing ? existing.isin : '';
    document.getElementById('txInFolio').value = existing ? existing.folio_no : '';
    document.getElementById('txInAmc').value = existing ? (existing.amc_name || '') : '';
    document.getElementById('txInDate').value = existing ? existing.tx_date : new Date().toISOString().slice(0, 10);
    document.getElementById('txInType').value = existing ? existing.tx_type : 'Purchase';
    document.getElementById('txInCat').value = existing ? (existing.category || 'Equity') : 'Equity';
    document.getElementById('txInUnits').value = existing ? Math.abs(existing.units) : '';
    document.getElementById('txInNav').value = existing ? existing.nav : '';
    document.getElementById('txInGross').value = existing ? Math.abs(existing.gross_amount) : '';
    document.getElementById('txInStamp').value = existing ? (existing.stamp_duty || 0) : 0;
    document.getElementById('txInStt').value = existing ? (existing.stt || 0) : 0;
    document.getElementById('txInDesc').value = existing ? (existing.description || '') : '';
    modal.classList.remove('hidden');
}

export async function submitTxModal(e) {
    e.preventDefault();
    const errEl = document.getElementById('txModalErr');
    errEl.classList.add('hidden');
    const editId = document.getElementById('txEditId').value;
    const payload = {
        fund_name: document.getElementById('txInFund').value.trim(),
        isin: document.getElementById('txInIsin').value.trim().toUpperCase(),
        folio_no: document.getElementById('txInFolio').value.trim(),
        amc_name: document.getElementById('txInAmc').value.trim(),
        tx_date: document.getElementById('txInDate').value,
        tx_type: document.getElementById('txInType').value,
        category: document.getElementById('txInCat').value,
        units: parseFloat(document.getElementById('txInUnits').value),
        nav: parseFloat(document.getElementById('txInNav').value),
        gross_amount: parseFloat(document.getElementById('txInGross').value),
        stamp_duty: parseFloat(document.getElementById('txInStamp').value) || 0,
        stt: parseFloat(document.getElementById('txInStt').value) || 0,
        description: document.getElementById('txInDesc').value.trim(),
    };
    const res = await apiFetch(editId ? `/api/transactions/${editId}` : '/api/transactions', {
        method: editId ? 'PUT' : 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
    });
    const data = await res.json();
    if (!res.ok) { errEl.textContent = data.error || 'Failed saving transaction'; errEl.classList.remove('hidden'); return; }
    closeTxModal();
    await window.loadTransactionsExplorer?.();
    await loadDashboard();
}

export async function deleteTxEntry(txId) {
    if (!confirm('Delete this transaction permanently? Portfolio holdings and capital gains will recalculate immediately.')) return;
    const res = await apiFetch(`/api/transactions/${txId}`, { method: 'DELETE' });
    if (!res.ok) { const d = await res.json().catch(() => ({})); alert(d.error || 'Delete failed'); return; }
    await window.loadTransactionsExplorer?.();
    await loadDashboard();
}
