// Toast UI is rendered and state-managed by the shared Alpine shell.
window.showToast = function(message) {
    window.dispatchEvent(new CustomEvent("runner-toast", {
        detail: String(message ?? ""),
    }));
};

window.redirectToDashboard = function(message) {
    if (message) {
        window.location.replace("/?toast=" + encodeURIComponent(message));
    } else {
        window.location.replace("/");
    }
};
