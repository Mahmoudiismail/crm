

window.dashboardStatus = function () {
    return {
        previous: null,

        init(initialStatus) {
            try {
                this.previous = this.snapshot(JSON.parse(initialStatus));
            } catch (_) {
                this.previous = null;
            }
            window.setInterval(() => this.refreshStatus(), 5000);
        },

        snapshot(value) {
            return JSON.stringify([
                value.running_tasks_count,
                value.queued_tasks_count,
                value.running_task_ids,
                value.queued_task_ids,
                value.waiting_for_app,
                value.last_task_id,
                value.last_run_at,
            ]);
        },

        async refreshStatus() {
            if (document.visibilityState !== "visible") return;
            try {
                const response = await fetch("/status", { cache: "no-store" });
                if (!response.ok) return;
                const current = await response.json();
                const next = this.snapshot(current);
                if (this.previous !== null && next !== this.previous) {
                    window.location.reload();
                    return;
                }
                this.previous = next;
            } catch (_) {
                // A temporary status request failure should not disrupt the dashboard.
            }
        },
    };
};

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
