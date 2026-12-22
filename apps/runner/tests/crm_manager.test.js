const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const source = fs.readFileSync(
    path.join(__dirname, "../src/runner/assets/js/crm-manager.js"),
    "utf8",
);

function createManager() {
    const calls = [];
    const responses = {
        "/api/crm/users": { success: true, data: { users: [{ id: "crm-1", email: "crm@example.com" }] } },
        "/api/crm/cache/clear": { success: true, data: { cleared: ["master-menus", "assignment-rules", "call-event-options"], all: true } },
        "/api/crm/tickets": { success: true, data: { count: 1, records: [{ id: "ticket-1", display_id: "T-1", display_name: "Test ticket", status: { name: "Open" }, priority: { name: "High" } }] } },
        "/api/crm/leads": { success: true, data: { count: 1, records: [{ id: "lead-1", display_id: "L-1", display_name: "Test lead", status: { name: "Open Lead" } }] } },
        "/api/crm/calls": { success: true, data: { count: 1, records: [{ id: "call-1", call_id: "C-1", call_type: "Inbound", _queue_status: "open" }] } },
        "/api/crm/assignment-rules": { success: true, data: [{ id: "rule-1", group_order: 1 }] },
        "/api/crm/master-menus": { success: true, data: { branches: [{ id: "branch-1", name: "Branch 1" }], teams: [{ id: "team-1", name: "Team 1" }], departments: [], types: [], subtypes: [], categories: [] } },
        "/api/crm/facebook/forms": { success: true, data: [{ form_id: "form-1", form_name: "Test form" }] },
        "/api/crm/logs": { success: true, data: [{ event: "crm_api_request", method: "GET", endpoint: "/medi-crm/vault/v1/task/ticket" }] },
        "/api/crm/records/cancel": { success: true, data: { cancelled: true } },
        "/api/crm/calls/report": { success: true, data: { count: 2, files: ["call_logs_2026-12-18.csv", "call_logs_2026-12-19.csv"] } },
        "/api/webex/users": { success: true, data: { users: [{ id: "webex-1", userName: "agent@example.com", emails: [{ value: "agent@example.com", primary: true }], active: false }, { id: "webex-2", userName: "person@example.com", emails: [{ value: "person@example.com", primary: true }], active: true }] } },
        "/api/wxcc/inventory": { success: true, data: { users: [{ id: "agent-1", email: "agent@example.com", contactCenterEnabled: true, siteName: "Cairo" }], sites: [], teams: [] } },
    };
    const context = {
        window: { confirm: () => true, prompt: () => "master-menus" },
        fetch: async (url) => {
            calls.push(url);
            const parsedUrl = new URL(url, "http://runner.local");
            const body = responses[parsedUrl.pathname];
            if (!body) throw new Error("Unexpected request: " + url);
            return { ok: true, json: async () => body };
        },
        console,
        Map,
        Set,
        Array,
        String,
        Boolean,
        JSON,
        Blob: class {},
        URL: { createObjectURL: () => "", revokeObjectURL: () => {} },
        URLSearchParams,
    };
    vm.runInNewContext(source, context);
    return { manager: context.window.crmManager(), calls };
}

test("CRM Manager opens with only the first CRM users request", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    assert.deepEqual(calls, ["/api/crm/users"]);
    assert.equal(manager.crmUsers.length, 1);
    assert.equal(manager.webexUsers.length, 0);
});

test("CRM Manager initialization is invoked only once by Alpine", () => {
    const template = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/templates.rs"),
        "utf8",
    );
    const componentTag = template.match(/<section\b(?=[^>]*\bx-data="crmManager\(\)")([^>]*)>/);
    assert.ok(componentTag, "CRM Manager Alpine section should exist");
    assert.doesNotMatch(componentTag[0], /\bx-init=/);
});

test("Webex users view loads the organization directory and WxCC agent inventory separately", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    await manager.selectTab("webex");
    assert.deepEqual(calls, [
        "/api/crm/users",
        "/api/webex/users",
        "/api/wxcc/inventory",
    ]);
    assert.equal(manager.crmUsers.length, 1);
    assert.equal(manager.wxccUsers.length, 1);
    assert.equal(manager.webexUsers.length, 2);
    assert.equal(manager.visibleUsers.length, 2);
    const disabledIdentity = manager.visibleUsers.find((user) => user.id === "webex-1");
    assert.equal(manager.wxccAgentStatus(disabledIdentity), "Disabled");
    assert.equal(manager.wxccSiteTeam(disabledIdentity), "Cairo");
    assert.equal(disabledIdentity.wxccUserId, "agent-1");
    assert.equal(manager.wxccUsers[0].id, "agent-1");
});

test("returning to a loaded tab reuses cached data until explicit refresh", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    await manager.selectTab("webex");
    await manager.selectTab("crm");
    await manager.selectTab("webex");
    assert.equal(calls.length, 3);
    await manager.refresh();
    assert.equal(calls.length, 5);
});

test("CRM Manager template removes the unused resources panel and duplicate WxCC tab", () => {
    const template = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/templates.rs"),
        "utf8",
    );
    assert.doesNotMatch(template, /Webex organization resources/i);
    assert.doesNotMatch(template, /activeTab='wxcc'/);
    assert.match(template, /Webex Users/);
    assert.match(template, /WxCC Users & Agents/);
});

test("CRM Manager restores all seven stable-v6 tabs in the agreed order", () => {
    const template = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/templates.rs"),
        "utf8",
    );
    const script = fs.readFileSync(
        path.join(__dirname, "../src/runner/assets/js/crm-manager.js"),
        "utf8",
    );
    const expected = [
        "Assignment Rules",
        "Facebook Forms",
        "Tickets",
        "Leads",
        "Calls",
        "Users & Agents",
        "API Log",
    ];
    const positions = expected.map((label) => script.indexOf('label: "' + label + '"'));
    assert.ok(positions.every((position) => position >= 0));
    assert.deepEqual([...positions].sort((a, b) => a - b), positions);
    for (const id of ["rules", "forms", "tickets", "leads", "calls", "users", "apilog"]) {
        assert.match(template, new RegExp("mainTab==='" + id + "'"));
    }
    assert.match(script, /async selectManagerTab\(tab\)/);
});

test("Tickets and Leads tabs load CRM.exe records lazily", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    await manager.selectManagerTab("tickets");
    assert.equal(manager.ticketRecords.length, 1);
    await manager.selectManagerTab("leads");
    assert.equal(manager.leadRecords.length, 1);
    const leadRequest = new URL(calls.find((url) => new URL(url, "http://runner.local").pathname === "/api/crm/leads"), "http://runner.local");
    assert.equal(leadRequest.searchParams.get("status_ids"), null, "V6 loads both Lead queues and filters status locally");
    assert.deepEqual(calls.map((url) => new URL(url, "http://runner.local").pathname), ["/api/crm/users", "/api/crm/master-menus", "/api/crm/tickets", "/api/crm/leads"]);
    assert.match(calls.find((url) => new URL(url, "http://runner.local").pathname === "/api/crm/tickets"), /request_id=crm-tickets-/);
    assert.match(calls.find((url) => new URL(url, "http://runner.local").pathname === "/api/crm/leads"), /request_id=crm-leads-/);
});

test("Calls tab generates the existing CSV report through CRM.exe", async () => {
    const { manager, calls } = createManager();
    await manager.generateCallsReport();
    assert.deepEqual(manager.callsReportFiles, ["call_logs_2026-12-18.csv", "call_logs_2026-12-19.csv"]);
    assert.deepEqual(calls, ["/api/crm/calls/report"]);
});

test("Calls tab exposes each CSV through the guarded Runner download route", () => {
    const template = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/templates.rs"),
        "utf8",
    );
    const routes = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/routes.rs"),
        "utf8",
    );
    const handlers = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/handlers.rs"),
        "utf8",
    );
    assert.match(template, /api\/crm\/calls\/download\?file=/);
    assert.match(routes, /route_path ===? "\/api\/crm\/calls\/download"/);
    assert.match(handlers, /starts_with\("call_logs_"\)/);
    assert.match(handlers, /canonical_file/);
});

test("Users & Agents contains separate CRM and WxCC subtabs", () => {
    const template = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/templates.rs"),
        "utf8",
    );
    assert.match(template, /CRM Users & Agents/);
    assert.match(template, /WxCC Users & Agents/);
    assert.match(template, /selectTab\('crm'\)/);
    assert.match(template, /selectTab\('webex'\)/);
});

test("record filters are sent to CRM.exe and reloads use a new request generation", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    manager.recordFilters.tickets.from_date = "2026-01-01";
    manager.recordFilters.tickets.to_date = "2026-12-31";
    manager.recordFilters.tickets.branch_ids = ["branch-a", "branch-b"];
    await manager.selectManagerTab("tickets");
    const request = new URL(calls.at(-1), "http://runner.local");
    assert.equal(request.searchParams.get("from_date"), "2026-01-01");
    assert.equal(request.searchParams.get("to_date"), "2026-12-31");
    assert.equal(request.searchParams.get("branch_ids"), "branch-a,branch-b");
    assert.equal(request.searchParams.get("status_ids"), manager.recordFilters.tickets.status_ids.join(","));
    const firstRequestId = request.searchParams.get("request_id");
    manager.recordRequests.tickets = { requestId: "crm-tickets-old" };
    await manager.reloadRecords("tickets");
    assert.ok(calls.some((url) => new URL(url, "http://runner.local").pathname === "/api/crm/records/cancel"));
    const secondRequest = new URL(calls.at(-1), "http://runner.local");
    assert.notEqual(secondRequest.searchParams.get("request_id"), firstRequestId);
});

test("Assignment Rules and Facebook Forms use CRM.exe-backed V6 routes", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    await manager.selectManagerTab("rules");
    assert.equal(manager.assignmentRules.length, 1);
    await manager.selectManagerTab("forms");
    assert.equal(manager.facebookForms.length, 1);
    assert.deepEqual(calls.map((url) => new URL(url, "http://runner.local").pathname), [
        "/api/crm/users",
        "/api/crm/assignment-rules",
        "/api/crm/master-menus",
        "/api/crm/facebook/forms",
    ]);
});

test("Calls tab loads the paginated JSON inventory independently from CSV export", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    await manager.selectManagerTab("calls");
    assert.equal(manager.callRecords.length, 1);
    const callRequest = new URL(calls.find((url) => new URL(url, "http://runner.local").pathname === "/api/crm/calls"), "http://runner.local");
    assert.equal(callRequest.searchParams.get("statuses"), "open");
    assert.ok(calls.some((url) => new URL(url, "http://runner.local").pathname === "/api/crm/calls"));
});

test("API Log tab loads redacted Runner and CRM API diagnostics", async () => {
    const { manager, calls } = createManager();
    await manager.init();
    await manager.selectManagerTab("apilog");
    assert.match(manager.apiLogText, /crm_api_request/);
    const routes = fs.readFileSync(path.join(__dirname, "../src/runner/gui/routes.rs"), "utf8");
    assert.match(routes, /route_path == "\/api\/crm\/logs"/);
    assert.ok(calls.some((url) => new URL(url, "http://runner.local").pathname === "/api/crm/logs"));
});

test("Tickets, Leads and Calls use V6-normalized table columns", async () => {
    const { manager } = createManager();
    await manager.init();
    await manager.selectManagerTab("tickets");
    assert.equal(manager.ticketRecords[0].displayId, "T-1");
    assert.equal(manager.ticketRecords[0].subject, "Test ticket");
    assert.ok(manager.recordColumns.includes("statusName"));
    await manager.selectManagerTab("leads");
    assert.equal(manager.leadRecords[0].displayId, "L-1");
    assert.equal(manager.leadRecords[0].subject, "Test lead");
    await manager.selectManagerTab("calls");
    assert.equal(manager.callRecords[0].callId, "C-1");
    assert.equal(manager.callRecords[0].queueStatus, "open");
});


test("CRM Manager defaults Calls to the first day of the current month", async () => {
    const { manager } = createManager();
    await manager.init();
    const now = new Date();
    const expected = now.getFullYear() + "-" + String(now.getMonth() + 1).padStart(2, "0") + "-01";
    assert.equal(manager.recordFilters.calls.from_date, expected);
});

test("Closed tickets remain available but are not selected by default", () => {
    const { manager } = createManager();
    const closed = manager.ticketStatusOptions.find((status) => status.label === "Closed");
    assert.ok(closed, "Closed must remain an on-demand status option");
    assert.ok(!manager.recordFilters.tickets.status_ids.includes(closed.id));
});

test("CRM user helpers read the nested user and agent-profile response", () => {
    const { manager } = createManager();
    manager.activeTab = "crm";
    const row = {
        user: {
            id: "crm-user-1",
            first_name: "Example",
            last_name: "Agent",
            email: "agent@example.invalid",
        },
        agent_profile: {
            user: {
                teams: [{ team: { name: "Operations" } }],
                branch_mappings: [{ branch: { name: "Cairo" } }],
            },
        },
    };
    assert.equal(manager.userName(row), "Example Agent");
    assert.equal(manager.userEmail(row), "agent@example.invalid");
    assert.equal(manager.crmBranchTeam(row), "Cairo, Operations");
    assert.equal(manager.crmBranchNames(row), "Cairo");
    assert.equal(manager.crmTeamNames(row), "Operations");
});

test("WxCC disabled state takes precedence over an open status and catalog IDs resolve", () => {
    const { manager } = createManager();
    manager.activeTab = "webex";
    manager.wxccSites = [{ id: "site-1", name: "Cairo Site" }];
    manager.wxccTeams = [{ id: "team-1", name: "Support Team" }];
    const user = {
        active: false,
        status: "OPEN",
        siteId: "site-1",
        teamIds: ["team-1"],
    };
    assert.equal(manager.wxccAgentStatus(user), "Disabled");
    assert.equal(manager.wxccSiteTeam(user), "Cairo Site / Support Team");
});

test("record-only filter controls are conditionally rendered and CRM Manager uses full width", () => {
    const template = fs.readFileSync(
        path.join(__dirname, "../src/runner/gui/templates.rs"),
        "utf8",
    );
    assert.match(template, /<template x-if="mainTab==='tickets' \|\| mainTab==='leads' \|\| mainTab==='calls'">/);
    assert.match(template, /layout_full_width\("CRM Manager", content\)/);
    assert.match(template, /sticky right-0 whitespace-nowrap bg-white/);
});


test("CRM user edit form keeps the nested user ID and membership selections", () => {
    const { manager } = createManager();
    const entry = {
        user: {
            id: "crm-user-42",
            first_name: "Example",
            last_name: "Agent",
            email: "agent@example.invalid",
            phone: "123",
            user_accesses: [{ access_group_id: "access-1", access_group: { id: "access-1", name: "Support" } }],
        },
        agent_profile: {
            id: "profile-42",
            active: true,
            role: "agent",
            branch_id: "branch-1",
            user: {
                branch_mappings: [{ branch_id: "branch-1", branch: { id: "branch-1", name: "Cairo" } }],
                teams: [{ team_id: "team-1", team: { id: "team-1", name: "Support" } }],
            },
        },
    };
    manager.crmUsers = [entry];
    manager.openCrmEditUser(entry);
    assert.equal(manager.crmUserModal.form.id, "crm-user-42");
    assert.equal(manager.crmUserModal.form.accessGroupId, "access-1");
    assert.equal(manager.crmUserModal.form.branchIds.length, 1);
    assert.equal(manager.crmUserModal.form.branchIds[0], "branch-1");
    assert.equal(manager.crmUserModal.form.teamIds.length, 1);
    assert.equal(manager.crmUserModal.form.teamIds[0], "team-1");
});

test("CRM user payload matches the stable V6 create contract", () => {
    const { manager } = createManager();
    const payload = manager.buildCrmUserPayload({
        first_name: "Example",
        last_name: "Agent",
        email: "agent@example.invalid",
        phone: "123",
        country_code: "+966",
        type: "user",
        accessGroupId: "access-1",
        branchIds: ["branch-1"],
        teamIds: ["team-1"],
        cognito_username: "agent-login",
        cognito_password: "test-password",
        also_create_agent: true,
        priline: "1001",
    });
    assert.equal(payload.crm_access_group_id, "access-1");
    assert.deepEqual(payload.branch_id, ["branch-1"]);
    assert.deepEqual(payload.team_id, ["team-1"]);
    assert.equal(payload.also_create_agent, true);
    assert.equal(payload.agent_profile.agent_id, "agent@example.invalid");
    assert.equal(payload.agent_profile.priline_number, "1001");
    assert.equal(payload.cognito_password, "test-password");
});


test("CRM user and agent profile statuses are visible and filterable", () => {
    const { manager } = createManager();
    manager.activeTab = "crm";
    manager.crmUsers = [{
        user: { id: "crm-user-9", first_name: "Disabled", last_name: "Agent", active: false, type: "user" },
        agent_profile: { id: "agent-profile-9", active: true, user: { teams: [], branch_mappings: [] } },
    }];
    assert.equal(manager.crmUserStatus(manager.crmUsers[0]), "Disabled");
    assert.equal(manager.crmAgentStatus(manager.crmUsers[0]), "Active");
    manager.userStatusFilter = "disabled";
    manager.userAgentStatusFilter = "agent_active";
    assert.equal(manager.visibleUsers.length, 1);
    manager.userAgentStatusFilter = "agent_inactive";
    assert.equal(manager.visibleUsers.length, 0);
});


test("CRM bulk updates are sent as one authenticated batch with per-user changes", async () => {
    const { manager } = createManager();
    manager.crmUsers = [
        { user: { id: "crm-user-1", email: "one@example.invalid", active: true }, agent_profile: { id: "profile-1", active: true, user: {} } },
        { user: { id: "crm-user-2", email: "two@example.invalid", active: true }, agent_profile: { id: "profile-2", active: true, user: {} } },
    ];
    manager.selectedUserIds = ["crm-user-1", "crm-user-2"];
    manager.crmBulkModal = {
        open: true, running: false, error: "", summary: "",
        applyUserStatus: true, userStatus: "inactive",
        applyAgentStatus: false, agentStatus: true,
        removeCognito: false, syncEmailIdentity: false,
        applyAccessGroup: false, accessGroupId: "",
        applyBranches: false, branchMode: "replace", branchIds: [],
        applyTeams: false, teamMode: "replace", teamIds: [],
    };
    let captured;
    manager.crmMutation = async (path, method, payload) => {
        captured = { path, method, payload };
        return { updated: 2, failed: 0, results: [{ user_id: "crm-user-1", success: true }, { user_id: "crm-user-2", success: true }] };
    };
    manager.loadTab = async () => {};
    await manager.applyCrmBulkUpdate();
    assert.equal(captured.path, "/api/crm/users/bulk");
    assert.equal(captured.method, "POST");
    assert.equal(captured.payload.updates.length, 2);
    assert.equal(captured.payload.updates[0].user_update.active, "inactive");
    assert.equal(captured.payload.updates[1].user_update.active, "inactive");
    assert.match(manager.crmBulkModal.summary, /Updated: 2, Failed: 0/);
});


test("CRM-only defaults do not hide disabled Webex identities", async () => {
    const { manager } = createManager();
    assert.equal(manager.userStatusFilter, "active");
    assert.equal(manager.userAgentStatusFilter, "has_profile");
    await manager.selectTab("webex");
    assert.equal(manager.userStatusFilter, "");
    assert.equal(manager.userAgentStatusFilter, "");
    await manager.selectTab("crm");
    assert.equal(manager.userStatusFilter, "active");
    assert.equal(manager.userAgentStatusFilter, "has_profile");
});

test("Calls are Active when source timestamps differ without changing either timestamp", () => {
    const { manager } = createManager();
    const source = {
        id: "call-1",
        call_start_time: "2026-12-21T08:00:00Z",
        call_end_time: "2026-12-21T08:04:00Z",
        status: { name: "Closed" },
    };
    const normalized = manager.normalizeCall(source, "open");
    assert.equal(normalized.callStatusName, "Active");
    assert.equal(normalized.startTimeFmt, "08:00");
    assert.equal(normalized.endTimeFmt, "08:04");
    assert.equal(source.call_start_time, "2026-12-21T08:00:00Z");
    assert.equal(source.call_end_time, "2026-12-21T08:04:00Z");
    assert.equal(normalized.raw, source);
});

test("Table sorting supports multiple ordered columns", () => {
    const { manager } = createManager();
    manager.activeTab = "crm";
    manager.tableSorts.users = [
        { field: "name", direction: "asc" },
        { field: "email", direction: "desc" },
    ];
    const rows = [
        { user: { first_name: "Alex", email: "a@example.invalid" } },
        { user: { first_name: "Alex", email: "z@example.invalid" } },
        { user: { first_name: "Zoe", email: "b@example.invalid" } },
    ];
    const sorted = manager.sortRows(rows, "users");
    assert.equal(sorted.map((row) => row.user.email).join(","), [
        "z@example.invalid",
        "a@example.invalid",
        "b@example.invalid",
    ].join(","));
});


test("CRM user sorting resolves branch/team labels and sorts date fields", () => {
    const { manager } = createManager();
    manager.activeTab = "crm";
    manager.masterMenus = { branches: [{ id: "b1", name: "Cairo" }], teams: [{ id: "t1", name: "Support" }] };
    const rows = [
        { user: { id: "u2", first_name: "Zoe", email: "z@example.invalid", created_at: "2026-02-01T00:00:00Z" }, agent_profile: { user: { branch_mappings: [{ branch_id: "b1" }], teams: [{ team_id: "t1" }] } } },
        { user: { id: "u1", first_name: "Alex", email: "a@example.invalid", created_at: "2026-01-01T00:00:00Z" }, agent_profile: { user: { branch_mappings: [], teams: [] } } },
    ];
    assert.equal(manager.crmBranchNames(rows[0]), "Cairo");
    assert.equal(manager.crmTeamNames(rows[0]), "Support");
    manager.tableSorts.users = [{ field: "name", direction: "asc" }];
    assert.deepEqual(Array.from(manager.sortRows(rows, "users"), (row) => row.user.id), ["u1", "u2"]);
    manager.tableSorts.users = [{ field: "created", direction: "desc" }];
    assert.deepEqual(Array.from(manager.sortRows(rows, "users"), (row) => row.user.id), ["u2", "u1"]);
});

test("Webex license catalog separates Contact Center and reports usage without displaying IDs", () => {
    const { manager } = createManager();
    manager.webexLicenses = [
        { id: "hidden-1", name: "Webex Calling - Professional", consumedUnits: 5, totalUnits: 20 },
        { id: "hidden-2", name: "Contact center Standard Agent", consumedUnits: 8, totalUnits: 10 },
    ];
    assert.equal(manager.standardWebexLicenses.length, 1);
    assert.equal(manager.contactCenterLicenses.length, 1);
    assert.equal(manager.licenseUsageLabel(manager.webexLicenses[0]), "Used 5 / 20 · Available 15");
    const template = fs.readFileSync(path.join(__dirname, "../src/runner/gui/templates.rs"), "utf8");
    assert.match(template, /Contact Center licenses/);
    assert.doesNotMatch(template, /x-text="license\.id"/);
});

test("Combined CRM and Webex create provisions identity and licenses before CRM user", async () => {
    const { manager } = createManager();
    manager.crmUserModal = {
        open: true, mode: "create", saving: false, error: "", steps: [], agentProfileId: "", originalAccessGroupId: "",
        form: { first_name: "Example", last_name: "Agent", email: "agent@example.invalid", phone: "123", country_code: "+966",
            type: "user", accessGroupId: "access-1", branchIds: [], teamIds: [], cognito_username: "", cognito_password: "",
            also_create_agent: false, priline: "", agentActive: true, agentRole: "agent", create_webex: true, license_ids: ["license-1"] },
    };
    const calls = [];
    manager.sendMutation = async (route, payload) => { calls.push({ route, payload }); return route.endsWith("/create") ? { already_exists: false } : { partial_success: false }; };
    manager.crmMutation = async (route, method, payload) => { calls.push({ route, method, payload }); return {}; };
    manager.loadTab = async () => {};
    await manager.saveCrmUser();
    assert.deepEqual(calls.map((call) => call.route), ["/api/webex/users/create", "/api/webex/users/licenses", "/api/crm/users"]);
    assert.equal(manager.crmUserModal.open, false);
    assert.equal(manager.crmUserModal.steps.length, 3);
});

test("Set Online updates the existing CRM agent profile through its authenticated route", async () => {
    const { manager } = createManager();
    const user = {
        user: { id: "crm-user-online", email: "online@example.invalid" },
        agent_profile: { id: "agent-profile-online", user_id: "crm-user-online", active: false, role: "agent", priline_number: "1001", branch_id: "branch-1" },
    };
    manager.crmUsers = [user];
    manager.crmMutation = async (path, method, payload) => {
        assert.equal(path, "/api/crm/agent-profiles/agent-profile-online");
        assert.equal(method, "POST");
        assert.equal(payload.user_id, "crm-user-online");
        assert.equal(payload.agent_id, "online@example.invalid");
        assert.equal(payload.active, true);
        return {};
    };
    manager.loadTab = async () => {};
    await manager.setCrmAgentOnline(user);
    assert.equal(manager.operationBusy, false);
});


test("Calls Duration Range applies both bounds and excludes records without duration", () => {
    const { manager } = createManager();
    manager.mainTab = "calls";
    manager.callRecords = [
        { id: "short", durationSeconds: 30 },
        { id: "inside", durationSeconds: 75 },
        { id: "long", durationSeconds: 180 },
        { id: "unknown", durationSeconds: "-" },
    ];
    manager.localFilters.calls.minDuration = "60";
    manager.localFilters.calls.maxDuration = "120";
    assert.deepEqual(
        Array.from(manager.visibleRecords, (record) => record.id),
        ["inside"],
    );
});


test("CRM Deactivate uses the existing inactive status value", async () => {
    const { manager } = createManager();
    const user = { user: { id: "crm-user-deactivate" }, agent_profile: null };
    let captured;
    manager.crmMutation = async (path, method, payload) => { captured = { path, method, payload }; return {}; };
    manager.loadTab = async () => {};
    await manager.deactivateCrmUser(user);
    assert.equal(captured.path, "/api/crm/users/crm-user-deactivate");
    assert.equal(captured.method, "PUT");
    assert.equal(captured.payload.active, "inactive");
    assert.equal(manager.operationBusy, false);
});


test("Facebook Forms bulk updates use the existing enable and branch PATCH routes", async () => {
    const { manager } = createManager();
    const first = { form_id: "form-1", form_name: "First", is_enabled: false, branch_id: "branch-old" };
    const second = { form_id: "form-2", form_name: "Second", is_enabled: false, branch_id: "branch-old" };
    manager.facebookForms = [first, second];
    manager.selectedFormIds = ["form-1", "form-2"];
    const requests = [];
    manager.sendMutation = async (path, payload, method) => { requests.push({ path, payload, method }); return {}; };
    await manager.applyFacebookFormsBulk("enable");
    assert.equal(first.is_enabled, true);
    assert.equal(second.is_enabled, true);
    manager.selectedFormIds = ["form-1", "form-2"];
    manager.bulkFormBranchId = "branch-new";
    await manager.applyFacebookFormsBulk("branch");
    assert.equal(requests.length, 4);
    assert.equal(requests[0].path, "/api/crm/facebook/forms/form-1/toggle-enabled");
    assert.equal(requests[0].payload.is_enabled, true);
    assert.equal(requests[2].path, "/api/crm/facebook/forms/form-1/branch");
    assert.equal(requests[2].payload.branch_id, "branch-new");
    assert.equal(first.branch_id, "branch-new");
    assert.equal(manager.operationBusy, false);
});


test("WxCC Suspend User updates active independently from Contact Center access", async () => {
    const { manager } = createManager();
    const user = { id: "identity-1", wxccUserId: "wxcc-1", active: true, contactCenterEnabled: true, email: "agent@example.invalid" };
    let captured;
    manager.sendMutation = async (path, payload) => { captured = { path, payload }; return {}; };
    manager.refresh = async () => {};
    await manager.setWxccUserActive(user, false);
    assert.equal(captured.path, "/api/wxcc/users/update");
    assert.equal(captured.payload.user_id, "wxcc-1");
    assert.equal(captured.payload.active, false);
    assert.equal(manager.operationBusy, false);
});


test("WxCC edit validates Agent Capability prerequisites before sending an update", async () => {
    const { manager } = createManager();
    let sent = false;
    manager.wxccEditForm = {
        user_id: "wxcc-1", site_id: "", team_ids: [], original_team_ids: [],
        skill_profile_id: "", agent_profile_id: "", multimedia_profile_id: "",
        contact_center_enabled: false, agent_capabilities_enabled: true,
        supervisor_capabilities_enabled: false,
    };
    manager.sendMutation = async () => { sent = true; };
    await manager.saveWxccUser();
    assert.equal(sent, false);
    assert.match(manager.operationError, /Select a Site/);
    assert.equal(manager.operationBusy, false);
});

test("WxCC partial edit omits unchanged empty team assignments", async () => {
    const { manager } = createManager();
    let captured;
    manager.wxccEditForm = {
        user_id: "wxcc-1", site_id: "site-1", team_ids: [], original_team_ids: [],
        skill_profile_id: "", agent_profile_id: "", multimedia_profile_id: "",
        contact_center_enabled: false, agent_capabilities_enabled: false,
        supervisor_capabilities_enabled: false,
    };
    manager.sendMutation = async (path, payload) => { captured = { path, payload }; return {}; };
    manager.refresh = async () => {};
    await manager.saveWxccUser();
    assert.equal(captured.path, "/api/wxcc/users/update");
    assert.equal(Object.hasOwn(captured.payload, "team_ids"), false);
});

test("WxCC edit sends an explicitly cleared Team assignment", async () => {
    const { manager } = createManager();
    let captured;
    manager.wxccEditForm = {
        user_id: "wxcc-1", site_id: "site-1", team_ids: [], original_team_ids: ["team-1"],
        skill_profile_id: "", agent_profile_id: "", multimedia_profile_id: "",
        contact_center_enabled: false, agent_capabilities_enabled: false,
        supervisor_capabilities_enabled: false,
    };
    manager.sendMutation = async (path, payload) => { captured = { path, payload }; return {}; };
    manager.refresh = async () => {};
    await manager.saveWxccUser();
    assert.deepEqual(Array.from(captured.payload.team_ids), []);
});

test("Tickets bulk update uses the CRM.exe bulk-ticket route with validated options and batches", async () => {
    const { manager } = createManager();
    manager.selectedTicketIds = ["ticket-1", "ticket-2", "ticket-3"];
    manager.bulkTicketModal = {
        open: true, running: false, batchSize: 2, clearAgentOnTeamChange: true,
        statusId: "status-closed", teamId: "team-7", error: "", summary: "",
    };
    const requests = [];
    manager.crmMutation = async (path, method, payload) => {
        requests.push({ path, method, payload });
        return {};
    };
    manager.reloadRecords = async (tab) => assert.equal(tab, "tickets");
    await manager.submitBulkTicketUpdate();
    assert.equal(requests.length, 2);
    assert.equal(requests[0].path, "/api/crm/tickets/bulk");
    assert.equal(requests[0].method, "POST");
    assert.equal(Array.from(requests[0].payload.ids).join(","), "ticket-1,ticket-2");
    assert.equal(requests[0].payload.status_id, "status-closed");
    assert.equal(requests[0].payload.assigned_team_id, "team-7");
    assert.equal(requests[0].payload.clear_agent_on_team_change, true);
    assert.equal(Array.from(requests[1].payload.ids).join(","), "ticket-3");
    assert.equal(Array.from(manager.selectedTicketIds).length, 0);
    assert.match(manager.bulkTicketModal.summary, /Updated: 3, Failed: 0/);
});

test("Calls bulk update delegates contact linking and event creation to CRM.exe", async () => {
    const { manager } = createManager();
    manager.selectedCallIds = ["call-1", "call-2"];
    manager.bulkCallModal = {
        open: true, running: false, linkContact: true, createIfMissingContact: true,
        firstName: "Refused", lastName: "Caller", genderId: "gender-1", nationalityId: "nation-1",
        createEvent: true, eventName: "consult_new_request", outcomeId: "outcome-1",
        error: "", summary: "",
    };
    let captured;
    manager.crmMutation = async (path, method, payload) => {
        captured = { path, method, payload };
        return { processed: 2, linked: 1, events_created: 2, failed: 0, errors: [] };
    };
    manager.reloadRecords = async (tab) => assert.equal(tab, "calls");
    await manager.submitBulkCallUpdate();
    assert.equal(captured.path, "/api/crm/calls/bulk");
    assert.equal(captured.method, "POST");
    assert.equal(Array.from(captured.payload.ids).join(","), "call-1,call-2");
    assert.equal(captured.payload.link_contact, true);
    assert.equal(captured.payload.create_if_missing_contact, true);
    assert.equal(captured.payload.create_event, true);
    assert.equal(captured.payload.event_name, "consult_new_request");
    assert.equal(Array.from(manager.selectedCallIds).length, 0);
    assert.match(manager.bulkCallModal.summary, /Linked: 1, Events: 2, Failed: 0/);
});

test("Ticket and Calls bulk routes and selection controls are present in the Runner UI", () => {
    const template = fs.readFileSync(path.join(__dirname, "../src/runner/gui/templates.rs"), "utf8");
    const recordsTemplateStart = template.indexOf("<template x-if=\"mainTab==='tickets' || mainTab==='leads' || mainTab==='calls'\">");
    const recordsTemplateEnd = template.lastIndexOf("</template>", template.indexOf('x-show="bulkTicketModal.open"'));
    const ticketModalStart = template.indexOf('x-show="bulkTicketModal.open"');
    const callModalStart = template.indexOf('x-show="bulkCallModal.open"');
    assert.ok(recordsTemplateStart >= 0 && recordsTemplateEnd > recordsTemplateStart);
    assert.ok(ticketModalStart > recordsTemplateEnd, "Ticket modal must be outside the records x-if template");
    assert.ok(callModalStart > ticketModalStart, "Call modal must follow the Ticket modal");

    const routes = fs.readFileSync(path.join(__dirname, "../src/runner/gui/routes.rs"), "utf8");
    const main = fs.readFileSync(path.join(__dirname, "../../crm/src/main.rs"), "utf8");
    const fetcher = fs.readFileSync(path.join(__dirname, "../../crm/src/crm/gui_fetcher.rs"), "utf8");
    assert.match(template, /Bulk Update Tickets/);
    assert.match(template, /Bulk Update Calls/);
    assert.match(routes, /crm-bulk-ticket-update/);
    assert.match(routes, /crm-bulk-call-update/);
    assert.match(main, /bulk_update_crm_tickets/);
    assert.match(main, /bulk_update_crm_calls/);
    assert.match(fetcher, /task\/bulk-ticket/);
    assert.match(fetcher, /task\/call-log\/\{call_log_id\}/);
    assert.match(fetcher, /task\/events/);
});


test("Calls bulk dialog caches event options after the first load", async () => {
    const { manager } = createManager();
    manager.selectedCallIds = ["call-1"];
    let requests = 0;
    manager.loadJson = async (url) => {
        assert.equal(url, "/api/crm/calls/event-options");
        requests += 1;
        return {
            event_names: [{ id: "consult_new_request", name: "Consult New Request" }],
            outcomes: [{ id: "outcome-1", name: "Completed" }],
        };
    };
    await manager.openBulkCallModal();
    assert.equal(manager.bulkCallModal.eventName, "consult_new_request");
    assert.equal(manager.bulkCallModal.outcomeId, "outcome-1");
    assert.equal(manager.bulkCallModal.summary, "Ready to process 1 call(s).");
    await manager.openBulkCallModal();
    assert.equal(requests, 1, "reopening the modal should reuse cached event options");
});

test("Concurrent Calls bulk dialogs share one event-options request", async () => {
    const { manager } = createManager();
    manager.selectedCallIds = ["call-1"];
    let requests = 0;
    let resolveOptions;
    manager.loadJson = async () => {
        requests += 1;
        return new Promise((resolve) => { resolveOptions = resolve; });
    };
    const first = manager.openBulkCallModal();
    const second = manager.openBulkCallModal();
    assert.equal(requests, 1);
    resolveOptions({
        event_names: [{ id: "event-1", name: "Event" }],
        outcomes: [{ id: "outcome-1", name: "Outcome" }],
    });
    await Promise.all([first, second]);
    assert.equal(requests, 1);
    assert.equal(manager.bulkCallModal.eventName, "event-1");
    assert.equal(manager.bulkCallModal.outcomeId, "outcome-1");
});


test("CRM cache clear calls the backend and invalidates loaded lookup state", async () => {
    const { manager, calls } = createManager();
    manager.loadedTabs = { rules: true, forms: true };
    manager.masterMenusLoaded = true;
    manager.callEventOptionsCache = { names: [], outcomes: [] };
    manager.mainTab = "users";
    manager.activeTab = "crm";

    await manager.clearCrmCache();

    assert.ok(calls.includes("/api/crm/cache/clear"));
    assert.ok(calls.includes("/api/crm/users"), "active CRM tab reloads after clearing cache");
    assert.equal(manager.masterMenusLoaded, false);
    assert.equal(manager.callEventOptionsCache, null);
});


test("CRM Manager selected cache clear forwards only selected groups", async () => {
    const { manager } = createManager();
    let selectedGroups = null;
    manager.clearCrmCache = async (groups) => { selectedGroups = groups; };

    await manager.clearSelectedCrmCache();

    assert.deepEqual(Array.from(selectedGroups), ["master-menus"]);
});
