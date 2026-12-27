let menuBound = false;

export function toggleMobileActionMenu() {
    const menu = document.getElementById('mobileActionMenu');
    if (!menu) return;
    menu.classList.toggle('hidden');

    if (!menuBound) {
        menuBound = true;
        document.addEventListener('click', (e) => {
            if (!e.target.closest('#mobileActionWrap')) {
                document.getElementById('mobileActionMenu')?.classList.add('hidden');
            }
        });
    }
}

export function closeMobileActionMenu() {
    document.getElementById('mobileActionMenu')?.classList.add('hidden');
}
