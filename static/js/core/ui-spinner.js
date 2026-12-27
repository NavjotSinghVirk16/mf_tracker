const SPINNER_SVG = `<svg class="w-3.5 h-3.5 animate-spin inline-block shrink-0" viewBox="0 0 24 24" fill="none">
    <circle class="opacity-25" cx="12" cy="12" r="10" stroke="currentColor" stroke-width="4"></circle>
    <path class="opacity-75" fill="currentColor" d="M4 12a8 8 0 018-8v4a4 4 0 00-4 4H4z"></path>
</svg>`;

export function setButtonBusy(btn, busy, busyLabel, idleHtml) {
    if (!btn) return;
    btn.disabled = busy;
    btn.classList.toggle('opacity-60', busy);
    btn.classList.toggle('cursor-not-allowed', busy);
    if (busy) {
        if (!btn.dataset.idleHtml) btn.dataset.idleHtml = idleHtml || btn.innerHTML;
        btn.innerHTML = `<span class="inline-flex items-center justify-center gap-1.5">${SPINNER_SVG}<span>${busyLabel}</span></span>`;
    } else {
        btn.innerHTML = idleHtml || btn.dataset.idleHtml || btn.innerHTML;
    }
}

export function showBoxSpinner(box, text) {
    if (!box) return;
    box.className = 'rounded-xl p-3 text-xs border bg-blue-950/40 border-blue-700/50 text-blue-200 flex items-center gap-2';
    box.innerHTML = `${SPINNER_SVG}<span>${text}</span>`;
    box.classList.remove('hidden');
}
