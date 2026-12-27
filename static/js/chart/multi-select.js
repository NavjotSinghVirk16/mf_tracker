import { escHtml } from '../core/index.js';

let outsideBound = false;

export function bindMultiSelectGlobals() {
    if (outsideBound) return;
    outsideBound = true;
    document.addEventListener('click', (e) => {
        if (!e.target.closest('[data-ms-root]')) {
            document.querySelectorAll('[data-ms-menu]').forEach(m => m.classList.add('hidden'));
        }
    });
}

export function toggleMultiSelectMenu(menuId) {
    const target = document.getElementById(menuId);
    if (!target) return;
    const wasHidden = target.classList.contains('hidden');
    document.querySelectorAll('[data-ms-menu]').forEach(m => m.classList.add('hidden'));
    if (wasHidden) target.classList.remove('hidden');
}

export function renderMultiSelectOptions({ listId, labelId, options, selectedSet, emptyLabel, onToggleFn, onClearFn }) {
    const listEl = document.getElementById(listId);
    const labelEl = document.getElementById(labelId);
    if (labelEl) {
        if (selectedSet.size === 0) labelEl.textContent = emptyLabel;
        else if (selectedSet.size === 1) {
            const firstKey = Array.from(selectedSet)[0];
            const found = options.find(o => o.value === firstKey);
            labelEl.textContent = found ? found.shortLabel : `1 Selected`;
        } else labelEl.textContent = `${selectedSet.size} Selected`;
    }
    if (!listEl) return;

    const clearRow = selectedSet.size > 0
        ? `<button type="button" onclick="${onClearFn}()" class="w-full text-left px-2.5 py-1.5 text-[11px] text-blue-400 hover:bg-cardHover border-b border-border/60 font-medium">Clear Selection (${selectedSet.size})</button>`
        : '';

    listEl.innerHTML = clearRow + options.map(opt => {
        const checked = selectedSet.has(opt.value);
        return `<label class="flex items-center gap-2 px-2.5 py-1.5 text-[11px] hover:bg-cardHover cursor-pointer select-none">
            <input type="checkbox" ${checked ? 'checked' : ''} onchange="${onToggleFn}('${escHtml(opt.value)}')"
                class="rounded border-border bg-bg text-blue-500 focus:ring-0" />
            <span class="truncate ${checked ? 'text-blue-300 font-semibold' : 'text-slate-200'}" title="${escHtml(opt.label)}">${escHtml(opt.shortLabel)}</span>
        </label>`;
    }).join('');
}

export function renderSingleSelectOptions({ listId, labelId, options, selectedValue, onSelectFn }) {
    const listEl = document.getElementById(listId);
    const labelEl = document.getElementById(labelId);
    const current = options.find(o => o.value === selectedValue) || options[0];
    if (labelEl && current) labelEl.textContent = current.label;
    if (!listEl) return;

    listEl.innerHTML = options.map(opt => {
        const active = opt.value === selectedValue;
        return `<button type="button" onclick="${onSelectFn}('${escHtml(opt.value)}')"
            class="w-full text-left px-2.5 py-1.5 text-[11px] hover:bg-cardHover flex items-center justify-between ${active ? 'text-blue-300 font-semibold bg-blue-600/15' : 'text-slate-200'}">
            <span>${escHtml(opt.label)}</span>
            ${active ? '<span class="text-blue-400">✓</span>' : ''}
        </button>`;
    }).join('');
}
