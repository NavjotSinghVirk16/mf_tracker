import { escHtml } from './api.js';

export function showAppToast(message, tone = 'info') {
    if (!message) return;
    let host = document.getElementById('mfToastHost');
    if (!host) {
        host = document.createElement('div');
        host.id = 'mfToastHost';
        host.className = 'fixed bottom-16 md:bottom-5 right-3 sm:right-5 z-40 flex flex-col gap-2 max-w-xs sm:max-w-sm pointer-events-none';
        document.body.appendChild(host);
    }
    while (host.children.length >= 2) host.firstElementChild?.remove();

    const dot = tone === 'success' ? 'bg-emerald-400' : (tone === 'warn' ? 'bg-amber-400' : 'bg-blue-400');
    const el = document.createElement('div');
    el.className = 'pointer-events-auto flex items-center gap-2.5 px-3.5 py-2.5 rounded-xl bg-card/95 backdrop-blur-md border border-border/90 shadow-xl text-xs text-slate-200 transition-all duration-300 opacity-0 translate-y-2';
    el.innerHTML = `<span class="w-2 h-2 rounded-full ${dot} shrink-0"></span><span class="leading-snug flex-1">${escHtml(message)}</span>`;
    host.appendChild(el);

    requestAnimationFrame(() => el.classList.remove('opacity-0', 'translate-y-2'));
    setTimeout(() => {
        el.classList.add('opacity-0', 'translate-y-2');
        setTimeout(() => el.remove(), 300);
    }, 4000);
}

let activeInfoPop = null;

export function hidePartialInfoPopover() {
    if (activeInfoPop) { activeInfoPop.remove(); activeInfoPop = null; }
}

export function showPartialInfoPopover(btnEl, text) {
    hidePartialInfoPopover();
    if (!btnEl || !text) return;
    const pop = document.createElement('div');
    pop.className = 'fixed z-50 max-w-xs p-3 rounded-xl bg-card border border-rose-500/60 shadow-2xl text-xs text-slate-100 leading-snug pointer-events-none';
    pop.textContent = text;
    document.body.appendChild(pop);
    const r = btnEl.getBoundingClientRect();
    const top = Math.min(window.innerHeight - pop.offsetHeight - 8, Math.max(8, r.bottom + 6));
    const left = Math.min(window.innerWidth - pop.offsetWidth - 8, Math.max(8, r.left - pop.offsetWidth / 2 + r.width / 2));
    pop.style.top = `${top}px`;
    pop.style.left = `${left}px`;
    activeInfoPop = pop;
}

export function partialInfoBadge(reason) {
    if (!reason) return '';
    const safe = escHtml(reason);
    return `<button type="button" aria-label="Partial history warning" data-partial-info="${safe}"
        onmouseenter="showPartialInfoPopover(this, this.dataset.partialInfo)"
        onmouseleave="hidePartialInfoPopover()"
        onpointerdown="event.stopPropagation(); clearTimeout(window.__mfHoldT); window.__mfHoldT = setTimeout(() => showPartialInfoPopover(this, this.dataset.partialInfo), 350)"
        onpointerup="clearTimeout(window.__mfHoldT)"
        onclick="event.stopPropagation(); showPartialInfoPopover(this, this.dataset.partialInfo)"
        class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-rose-500/20 text-rose-400 border border-rose-500/60 hover:bg-rose-500/30 text-[11px] font-extrabold leading-none shrink-0 cursor-pointer select-none">!</button>`;
}

export function ambiguousInfoBadge(reason = 'Pending or held items excluded until reviewed. Tap to open Action Needed.') {
    const safe = escHtml(reason);
    return `<button type="button" aria-label="Ambiguous transaction review warning" data-partial-info="${safe}"
        onmouseenter="showPartialInfoPopover(this, this.dataset.partialInfo)"
        onmouseleave="hidePartialInfoPopover()"
        onpointerdown="event.stopPropagation(); window.__mfAmbHeld = false; clearTimeout(window.__mfAmbT); window.__mfAmbT = setTimeout(() => { window.__mfAmbHeld = true; showPartialInfoPopover(this, this.dataset.partialInfo); }, 350)"
        onpointerup="clearTimeout(window.__mfAmbT)"
        onpointercancel="clearTimeout(window.__mfAmbT); window.__mfAmbHeld = false"
        onclick="event.stopPropagation(); clearTimeout(window.__mfAmbT); if (window.__mfAmbHeld) { window.__mfAmbHeld = false; return; } hidePartialInfoPopover(); window.openHitlReviewModal?.()"
        class="inline-flex items-center justify-center w-4 h-4 rounded-full bg-amber-500/20 text-amber-300 border border-amber-400/70 hover:bg-amber-500/35 text-[11px] font-extrabold leading-none shrink-0 cursor-pointer select-none">!</button>`;
}

if (typeof document !== 'undefined') {
    document.addEventListener('click', (e) => { if (!e.target.closest('[data-partial-info]')) hidePartialInfoPopover(); });
}
