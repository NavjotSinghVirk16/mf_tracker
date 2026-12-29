import { apiFetch, escHtml, formatUtcToLocal, isReadOnlyView } from '../core/index.js';
import { loadDashboard } from '../overview/index.js';
import { setButtonBusy, showBoxSpinner } from '../core/index.js';

function setCasDropHighlight(active) {
    const card = document.getElementById('casDropCard');
    if (!card) return;
    card.classList.toggle('border-blue-500', active);
    card.classList.toggle('bg-blue-950/20', active);
    card.classList.toggle('ring-2', active);
    card.classList.toggle('ring-blue-500/40', active);
}

export function handleCasDragOver(e) {
    e.preventDefault();
    if (isReadOnlyView()) return;
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
    setCasDropHighlight(true);
}

export function handleCasDragLeave(e) {
    const card = document.getElementById('casDropCard');
    if (card && e.relatedTarget && card.contains(e.relatedTarget)) return;
    setCasDropHighlight(false);
}

export function handleCasFileDrop(e) {
    e.preventDefault();
    setCasDropHighlight(false);
    if (isReadOnlyView()) return;
    const files = e.dataTransfer?.files;
    const input = document.getElementById('casFileInput');
    if (!files?.length || !input) return;
    const pdf = Array.from(files).find(f => f.type === 'application/pdf' || f.name.toLowerCase().endsWith('.pdf'));
    if (!pdf) {
        const resBox = document.getElementById('casUploadResult');
        if (resBox) {
            resBox.className = 'rounded-xl p-3 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
            resBox.textContent = 'Please drop a valid .pdf CAS statement.';
            resBox.classList.remove('hidden');
        }
        return;
    }
    const dt = new DataTransfer();
    dt.items.add(pdf);
    input.files = dt.files;
}

export async function exportExcel() {
    const btn = document.getElementById('btnExportXlsx');
    setButtonBusy(btn, true, 'Generating...', '<span>Export .XLSX</span>');
    try {
        const res = await apiFetch('/api/export/xlsx');
        if (!res.ok) throw new Error('Export failed');
        const blob = await res.blob();
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = `mf_portfolio_ledger_${new Date().toISOString().slice(0, 10)}.xlsx`;
        a.click();
        URL.revokeObjectURL(url);
    } finally {
        setButtonBusy(btn, false, '', '<span>Export .XLSX</span>');
    }
}

export async function handleCasUpload(e, confirmMismatch = false) {
    if (e) e.preventDefault();
    if (isReadOnlyView()) {
        alert('CAS imports are disabled while viewing a shared portfolio. Return to your own vault first.');
        return;
    }
    const btn = document.getElementById('casUploadBtn');
    const resBox = document.getElementById('casUploadResult');
    const fileInput = document.getElementById('casFileInput');
    if (!fileInput.files.length) return;

    const formData = new FormData();
    formData.append('file', fileInput.files[0]);
    const pwd = document.getElementById('casPdfPass').value.trim();
    if (pwd) formData.append('password', pwd);
    if (confirmMismatch) formData.append('confirm_mismatch', 'true');

    setButtonBusy(btn, true, 'Parsing & Importing CAS...', 'Upload & Reconcile CAS');
    showBoxSpinner(resBox, 'Decrypting PDF, parsing transactions, and reconciling units... Please wait.');

    try {
        const res = await apiFetch('/api/cas/upload', { method: 'POST', body: formData });
        const data = await res.json();
        if (!res.ok) throw new Error(data.error || 'CAS upload failed');
        if (data.requires_confirmation) {
            resBox.classList.add('hidden');
            document.getElementById('casMismatchList').innerHTML = (data.mismatches || []).map(m =>
                `<div class="bg-bg border border-border rounded-xl p-2.5">
                    <div class="font-semibold text-amber-300">${escHtml(m.field)}</div>
                    <div class="text-slate-400">Your Vault: <b class="text-slate-200">${escHtml(m.existing_value)}</b></div>
                    <div class="text-slate-400">CAS PDF: <b class="text-rose-300">${escHtml(m.cas_value)}</b></div>
                </div>`
            ).join('');
            document.getElementById('casMismatchModal')?.classList.remove('hidden');
            return;
        }

        const histHtml = (data.missing_history || []).length > 0
            ? `<div class="mt-2 pt-2 border-t border-sky-700/40 text-sky-200 space-y-1">
                <div class="font-semibold">Partial CAS History Detected (${data.missing_history.length} fund(s)):</div>
                <div class="text-[11px] text-sky-300/90">Opening balance baseline applied so Value & Cost stay accurate; XIRR & Tax Harvesting for these funds await earlier CAS statements.</div>
                ${data.missing_history.map(m => `<div>• ${escHtml(m.fund_name)} (${escHtml(m.folio_no)}): Opening <b>${m.opening_units.toFixed(3)}u</b> before ${escHtml(m.statement_from)}${m.is_gap_redemption ? ' <span class="text-amber-300 font-semibold">(unrecorded redemption in gap)</span>' : ''}</div>`).join('')}
               </div>`
            : '';
        const warnHtml = (data.reconciliation_warnings || []).length > 0
            ? `<div class="mt-2 pt-2 border-t border-amber-700/40 text-amber-300 space-y-1">
                <div class="font-semibold">Parse / Unit Discrepancies (${data.reconciliation_warnings.length}):</div>
                ${data.reconciliation_warnings.map(w => `<div>• ${escHtml(w.fund_name)} (${escHtml(w.folio_no)}): Calc <b>${w.calculated_units}</b> vs CAS <b>${w.cas_printed_balance}</b></div>`).join('')}
               </div>`
            : '';
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300';
        resBox.innerHTML = `<div><b>Import Complete:</b> Parsed ${data.total_parsed} rows (${data.inserted_count} new, ${data.skipped_duplicates} duplicates skipped).</div>${histHtml}${warnHtml}`;
        await loadCasImportHistory();
        await loadDashboard();
    } catch (err) {
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
        resBox.textContent = err.message;
    } finally {
        setButtonBusy(btn, false, '', 'Upload & Reconcile CAS');
    }
}

export function rejectCasMismatch() {
    document.getElementById('casMismatchModal')?.classList.add('hidden');
    const resBox = document.getElementById('casUploadResult');
    if (resBox) {
        resBox.className = 'rounded-xl p-3.5 text-xs border bg-amber-950/40 border-amber-700/50 text-amber-200';
        resBox.textContent = 'CAS import rejected due to identity mismatch. No transactions were added.';
        resBox.classList.remove('hidden');
    }
}

export async function confirmCasMismatch() {
    document.getElementById('casMismatchModal')?.classList.add('hidden');
    await handleCasUpload(null, true);
}

let cachedCasImports = [];

export async function loadCasImportHistory() {
    const listEl = document.getElementById('casHistoryList');
    if (!listEl || isReadOnlyView()) return;
    const res = await apiFetch('/api/cas/imports');
    if (!res.ok) return;
    cachedCasImports = await res.json();
    const pipeVaultMeta = document.getElementById('pipeVaultMeta');
    const pipeVaultBadge = document.getElementById('pipeVaultBadge');
    if (pipeVaultMeta) {
        pipeVaultMeta.textContent = cachedCasImports.length > 0
            ? `Last: ${formatUtcToLocal(cachedCasImports[0].imported_at)}`
            : 'No statements imported yet';
    }
    if (pipeVaultBadge) {
        pipeVaultBadge.textContent = `${cachedCasImports.length} batch${cachedCasImports.length === 1 ? '' : 'es'}`;
    }
    renderCasImportHistory();
}

export function renderCasImportHistory() {
    const listEl = document.getElementById('casHistoryList');
    if (!listEl) return;
    const onlyChanges = Boolean(document.getElementById('casChangesOnlyToggle')?.checked);
    const items = onlyChanges
        ? cachedCasImports.filter(c => (c.inserted_count || 0) > 0 || (c.active_tx_count || 0) > 0)
        : cachedCasImports;
    if (items.length === 0) {
        const msg = cachedCasImports.length === 0 ? 'No CAS statements imported yet.' : 'No CAS imports resulted in new database transactions.';
        listEl.innerHTML = `<div class="rounded-xl bg-bg border border-border p-4 text-center text-slate-500">${msg}</div>`;
        return;
    }
    listEl.innerHTML = `<div data-pingpong="reset" class="w-full max-w-full overflow-x-auto no-scrollbar border border-border rounded-xl">
        <table class="w-full text-left text-xs whitespace-nowrap">
            <thead class="bg-bg text-slate-400 border-b border-border">
                <tr>
                    <th class="px-3.5 py-2.5">Statement File</th>
                    <th class="px-3.5 py-2.5">Period Covered</th>
                    <th class="px-3.5 py-2.5">Linked Txns</th>
                    <th class="px-3.5 py-2.5">Imported</th>
                    <th class="px-3.5 py-2.5 text-right">Action</th>
                </tr>
            </thead>
            <tbody class="divide-y divide-border/60">${items.map(c => `<tr>
                <td class="px-3.5 py-2.5 font-semibold text-slate-200">${escHtml(c.file_name || `CAS Import #${c.id}`)}</td>
                <td class="px-3.5 py-2.5 font-mono text-[11px] text-slate-300">${escHtml(c.statement_from)} → ${escHtml(c.statement_to)}</td>
                <td class="px-3.5 py-2.5"><b>${c.active_tx_count}</b> linked <span class="text-slate-500">(${c.skipped_count} dup)</span></td>
                <td class="px-3.5 py-2.5 text-slate-400">${escHtml(formatUtcToLocal(c.imported_at))}</td>
                <td class="px-3.5 py-2.5 text-right">
                    <button type="button" onclick="undoSpecificCasImport(${c.id}, '${escHtml(c.file_name || `Import #${c.id}`)}')"
                        class="px-2.5 py-1 rounded-lg bg-red-600/20 hover:bg-red-600/30 text-red-300 border border-red-500/30 text-[11px] font-medium">
                        Undo Import
                    </button>
                </td>
            </tr>`).join('')}</tbody>
        </table>
    </div>`;
}

export async function undoSpecificCasImport(id, label) {
    if (isReadOnlyView()) return;
    if (!confirm(`Undo '${label}'? All transactions inserted by this CAS import will be permanently removed.`)) return;
    const resBox = document.getElementById('casUploadResult');
    const res = await apiFetch(`/api/cas/imports/${id}`, { method: 'DELETE' });
    const data = await res.json();
    resBox.className = res.ok
        ? 'rounded-xl p-3.5 text-xs border bg-emerald-950/40 border-emerald-700/50 text-emerald-300'
        : 'rounded-xl p-3.5 text-xs border bg-red-950/40 border-red-700/50 text-red-300';
    resBox.textContent = res.ok ? data.message : (data.error || 'Failed undoing CAS import');
    resBox.classList.remove('hidden');
    if (res.ok) { await loadCasImportHistory(); await loadDashboard(); }
}

