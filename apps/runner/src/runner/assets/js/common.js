
window.runnerShell = function () {
    return {
        mobileMenuOpen: false,
        toastMessage: "",
        toastVisible: false,

        init() {
            const params = new URLSearchParams(window.location.search);
            const toast = params.get("toast");
            if (toast) {
                this.showToast(toast);
                const cleanUrl = window.location.protocol + "//" + window.location.host + window.location.pathname;
                window.history.replaceState({ path: cleanUrl }, "", cleanUrl);
            }
        },

        showToast(message) {
            this.toastMessage = String(message ?? "");
            this.toastVisible = true;
            window.setTimeout(() => { this.toastVisible = false; }, 4000);
        },
    };
};

// Shared, non-UI utility used by form scheduling helpers.
function debounce(func, wait) {
    let timeout;
    return function executedFunction(...args) {
        const later = () => {
            clearTimeout(timeout);
            func(...args);
        };
        clearTimeout(timeout);
        timeout = setTimeout(later, wait);
    };
}
