// Alpine component for the Runner CRM Manager inventory page.
window.crmManager = function () {
    return {
        activeTab: "crm",
        loading: false,
        error: "",
        crmUsers: [],
        webexUsers: [],
        wxccUsers: [],
        webexLicenses: [],
        filters: { crm: "", webex: "", wxcc: "" },

        get tabTitle() {
            return {
                crm: "CRM Users",
                webex: "Webex Organization Users",
                wxcc: "WxCC Contact Center Agents",
            }[this.activeTab];
        },

        get visibleUsers() {
            const rows = this.activeTab === "crm"
                ? this.crmUsers
                : this.activeTab === "webex"
                    ? this.webexUsers
                    : this.wxccUsers;
            const query = (this.filters[this.activeTab] || "").trim().toLowerCase();
            if (!query) return rows;
            return rows.filter((user) =>
                [this.userName(user), this.userEmail(user), user.id, user.userId]
                    .some((value) => String(value || "").toLowerCase().includes(query))
            );
        },

        async init() {
            await this.refresh();
        },

        async loadJson(path) {
            const response = await fetch(path, { cache: "no-store" });
            const body = await response.json();
            if (!response.ok || body.success !== true) {
                const message = body?.error?.message || "Backend request failed";
                throw new Error(message);
            }
            return body.data || {};
        },

        async refresh() {
            this.loading = true;
            this.error = "";
            const results = await Promise.allSettled([
                this.loadJson("/api/crm/users"),
                this.loadJson("/api/webex/users"),
                this.loadJson("/api/wxcc/inventory"),
                this.loadJson("/api/webex/licenses"),
            ]);
            const failures = [];
            if (results[0].status === "fulfilled") {
                this.crmUsers = Array.isArray(results[0].value.users) ? results[0].value.users : [];
            } else failures.push("CRM: " + results[0].reason.message);
            if (results[1].status === "fulfilled") {
                this.webexUsers = Array.isArray(results[1].value.users) ? results[1].value.users : [];
            } else failures.push("Webex: " + results[1].reason.message);
            if (results[2].status === "fulfilled") {
                this.wxccUsers = Array.isArray(results[2].value.users) ? results[2].value.users : [];
            } else failures.push("WxCC: " + results[2].reason.message);
            if (results[3].status === "fulfilled") {
                this.webexLicenses = Array.isArray(results[3].value.licenses) ? results[3].value.licenses : [];
            } else failures.push("Webex licenses: " + results[3].reason.message);
            this.error = failures.join(" | ");
            this.loading = false;
        },

        userName(user) {
            const name = user.displayName || user.name ||
                [user.firstName || user.givenName, user.lastName || user.familyName]
                    .filter(Boolean).join(" ");
            return name || user.userName || user.email || "—";
        },

        userEmail(user) {
            if (typeof user.email === "string") return user.email;
            if (typeof user.emailAddress === "string") return user.emailAddress;
            if (Array.isArray(user.emails)) {
                const primary = user.emails.find((entry) => entry && entry.primary) || user.emails[0];
                return primary?.value || "";
            }
            return "";
        },

        exportCurrent() {
            const rows = this.visibleUsers;
            if (!rows.length) return;
            const keys = Array.from(new Set(rows.flatMap((row) => Object.keys(row))));
            const csvCell = (value) => {
                if (value === null || value === undefined) return '""';
                const text = typeof value === "object" ? JSON.stringify(value) : String(value);
                return '"' + text.replace(/"/g, '""') + '"';
            };
            const csv = [keys.map(csvCell).join(",")]
                .concat(rows.map((row) => keys.map((key) => csvCell(row[key])).join(",")))
                .join("\r\n");
            const blob = new Blob(["\uFEFF", csv], { type: "text/csv;charset=utf-8" });
            const url = URL.createObjectURL(blob);
            const link = document.createElement("a");
            link.href = url;
            link.download = this.activeTab + "-users.csv";
            document.body.appendChild(link);
            link.click();
            link.remove();
            URL.revokeObjectURL(url);
        },
    };
};
