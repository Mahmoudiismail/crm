// Alpine component for the Runner CRM Manager inventory page.
window.crmManager = function () {
    return {
        mainTab: "users",
        managerTabs: [
            { id: "rules", label: "Assignment Rules" },
            { id: "forms", label: "Facebook Forms" },
            { id: "tickets", label: "Tickets" },
            { id: "leads", label: "Leads" },
            { id: "calls", label: "Calls" },
            { id: "users", label: "Users & Agents" },
            { id: "apilog", label: "API Log" },
        ],
        sectionStatus: {
            rules: "Assignment Rules are loaded through the stable V6 CRM API.",
            forms: "Facebook Forms are loaded and updated through the stable V6 social API.",
            tickets: "",
            leads: "",
            calls: "Calls inventory uses the stable V6 task/call-log endpoint; CSV report export remains available.",
        },
        apiLogText: "",
        ruleSearch: "",
        ruleFilters: { branchIds: [], categoryId: "", typeId: "", subtypeId: "" },
        formSearch: "",
        formFilters: { branchId: "", status: "", enabled: "" },
        userStatusFilter: "active",
        userAgentStatusFilter: "has_profile",
        userRoleFilter: "",
        userDesktopProfileFilter: "",
        userSkillProfileFilter: "",
        userContactCenterFilter: "",
        tableSorts: { users: [], tickets: [], leads: [], calls: [], rules: [], forms: [], apilog: [] },
        detailModal: { open: false, title: "", loading: false, data: null, error: "" },
        userTypeFilter: "",
        userAccessGroupFilter: "",
        userBranchFilter: "",
        userSiteFilter: "",
        userTeamFilter: "",
        userUpdatedFrom: "",
        userUpdatedTo: "",
        apiLogFilter: "",
        apiLogMethodFilter: "",
        apiLogOnlyErrors: false,
        activeTab: "crm",
        loading: false,
        error: "",
        crmUsers: [],
        assignmentRules: [],
        masterMenus: { branches: [], teams: [], departments: [], types: [], subtypes: [], categories: [] },
        newRuleForm: { branchIds: [], category: "", type: "", subtype: "", routes: [{ team_id: "", department: "ALL", priority: "ALL" }] },
        ruleDetail: null,
        ruleRoutesJson: "[]",
        facebookForms: [],
        selectedFormIds: [],
        bulkFormBranchId: "",
        ticketRecords: [],
        leadRecords: [],
        callRecords: [],
        selectedTicketIds: [],
        selectedCallIds: [],
        eventNameOptions: [],
        eventOutcomeOptions: [],
        callEventOptionsCache: null,
        callEventOptionsPromise: null,
        cacheBusy: false,
        bulkTicketModal: { open: false, running: false, batchSize: 100, clearAgentOnTeamChange: true, statusId: "", teamId: "", error: "", summary: "" },
        bulkCallModal: { open: false, running: false, linkContact: true, createIfMissingContact: false, firstName: "Refused", lastName: "Refused", genderId: "8bcb4464-c6c5-4bde-a5c9-e5c8b6541823", nationalityId: "989dfa4b-0c74-4d33-86c5-69e95b7fc835", createEvent: true, eventName: "consult_new_request", outcomeId: "f5740522-aecc-4913-a404-4fc37c9f7d23", error: "", summary: "" },
        recordFilter: "",
        localFilters: {
            tickets: { priorityName: "", teamName: "", assignedUserName: "", createdByName: "", assignmentType: "" },
            leads: { statusName: "", priorityName: "", formName: "", teamName: "", assignedUserName: "", assignmentType: "" },
            calls: { callType: "", eventType: "", assignedUserName: "", contactStatus: "", minDuration: "", maxDuration: "" }
        },
        masterMenusLoaded: false,
        masterMenusLoading: false,
        ticketStatusOptions: [{"id":"275688a4-df41-4725-ae56-fd2deab9c1c9","label":"Open"},{"id":"f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0","label":"Follow-up"},{"id":"a1405c6e-50eb-4c65-a1ac-d2142c190bb0","label":"On-hold"},{"id":"399a4f01-af8c-4272-8255-a3c9996066bf","label":"Expired"},{"id":"46282444-7951-42eb-a27e-b2bc65c53727","label":"Closed"}],
        leadStatusOptions: [{"id":"18475e12-5da6-4680-aa76-6bf94703c0a6","label":"Open Lead"},{"id":"eabeb5a3-b853-40ae-b7b4-927964cc993a","label":"Secondary Lead"}],
        callStatusOptions: [{ id: "open", label: "Open" }, { id: "closed", label: "Closed" }],
        recordFilters: {
            tickets: { from_date: "", to_date: "", branch_ids: ["f23eb0c9-9c13-4e93-bec4-6f955168a70c","9b04f9d0-75c6-43c1-bdfe-651e2c7e8b08","c7f957ba-108f-49d9-96c1-34ca14effd0c","74dc9ef0-1f76-4373-97a4-eb0b815caf61","27ae256e-a6eb-4a1c-9db6-3fed7ba67f8a","419990fa-49a8-4c95-b2dc-51d337c8fed3"], status_ids: ["275688a4-df41-4725-ae56-fd2deab9c1c9","f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0","a1405c6e-50eb-4c65-a1ac-d2142c190bb0","399a4f01-af8c-4272-8255-a3c9996066bf"] },
            leads: { from_date: "", to_date: "", branch_ids: ["f23eb0c9-9c13-4e93-bec4-6f955168a70c","9b04f9d0-75c6-43c1-bdfe-651e2c7e8b08","c7f957ba-108f-49d9-96c1-34ca14effd0c","74dc9ef0-1f76-4373-97a4-eb0b815caf61","27ae256e-a6eb-4a1c-9db6-3fed7ba67f8a","419990fa-49a8-4c95-b2dc-51d337c8fed3"] },
            calls: { from_date: "", to_date: "", branch_ids: ["f23eb0c9-9c13-4e93-bec4-6f955168a70c","9b04f9d0-75c6-43c1-bdfe-651e2c7e8b08","c7f957ba-108f-49d9-96c1-34ca14effd0c","74dc9ef0-1f76-4373-97a4-eb0b815caf61","27ae256e-a6eb-4a1c-9db6-3fed7ba67f8a","419990fa-49a8-4c95-b2dc-51d337c8fed3"], statuses: ["open"] }
        },
        recordRequests: { tickets: null, leads: null, calls: null },
        recordGenerations: { tickets: 0, leads: 0, calls: 0 },
        recordLoading: { tickets: false, leads: false, calls: false },
        callsReportFiles: [],
        webexUsers: [],
        wxccUsers: [],
        wxccSites: [],
        wxccTeams: [],
        wxccSkillProfiles: [],
        wxccAgentProfiles: [],
        wxccMultimediaProfiles: [],
        webexLicenses: [],
        webexLocations: [],
        webexWorkspaces: [],
        webexPlaces: [],
        createOpen: false,
        editOpen: false,
        licenseOpen: false,
        wxccEditOpen: false,
        wxccEditLoading: false,
        wxccEditForm: { user_id: "", site_id: "", team_ids: [], original_team_ids: [], skill_profile_id: "", agent_profile_id: "", multimedia_profile_id: "", contact_center_enabled: false, agent_capabilities_enabled: false, supervisor_capabilities_enabled: false },
        licenseUserEmail: "",
        selectedLicenseIds: [],
        licenseResultText: "",
        operationBusy: false,
        operationError: "",
        operationUnknown: false,
        createForm: { full_name: "", email: "", assign_licenses: false, license_ids: [], provision_wxcc: false, site_id: "", team_ids: [], skill_profile_id: "", agent_profile_id: "", multimedia_profile_id: "" },
        operationSteps: [],
        pendingWxccProvision: null,
        selectedUserIds: [],
        bulkEditOpen: false,
        bulkTargetTab: "webex",
        bulkResults: [],
        bulkForm: { apply_first_name: false, first_name: "", apply_last_name: false, last_name: "", apply_display_name: false, display_name: "", apply_title: false, title: "", apply_site_id: false, site_id: "", apply_team_ids: false, team_ids: [], apply_skill_profile_id: false, skill_profile_id: "", apply_agent_profile_id: false, agent_profile_id: "", apply_multimedia_profile_id: false, multimedia_profile_id: "", apply_contact_center_enabled: false, contact_center_enabled: true, apply_agent_capabilities_enabled: false, agent_capabilities_enabled: true, apply_supervisor_capabilities_enabled: false, supervisor_capabilities_enabled: false },
        editForm: { user_id: "", first_name: "", last_name: "", display_name: "", title: "" },
        filters: { crm: "", webex: "", wxcc: "" },
        crmUserModal: {
            open: false, mode: "create", saving: false, completed: false, error: "", steps: [],
            agentProfileId: "", originalAccessGroupId: "",
            form: {
                first_name: "", last_name: "", email: "", phone: "",
                country_code: "+966", type: "user", accessGroupId: "",
                branchIds: [], teamIds: [], cognito_username: "",
                cognito_password: "", also_create_agent: true, priline: "",
                agentActive: true, agentRole: "agent", create_webex: true, license_ids: []
            }
        },
        crmBulkModal: {
            open: false, running: false, error: "", summary: "",
            applyUserStatus: false, userStatus: "active",
            applyAgentStatus: false, agentStatus: true,
            removeCognito: false, syncEmailIdentity: false,
            applyAccessGroup: false, accessGroupId: "",
            applyBranches: false, branchMode: "replace", branchIds: [],
            applyTeams: false, teamMode: "replace", teamIds: []
        },

        get tabTitle() {
            return {
                crm: "CRM Users & Agents",
                webex: "WxCC Users & Agents",
            }[this.activeTab];
        },

        get currentRecords() { return this.mainTab === "tickets" ? this.ticketRecords : (this.mainTab === "calls" ? this.callRecords : this.leadRecords); },
        get recordColumns() {
            return ({
                tickets: ["displayId", "subject", "statusName", "priorityName", "patientName", "branchName", "deptName", "typeName", "subTypeName", "categoryName", "teamName", "assignedUserName", "createdAt", "updatedAt"],
                leads: ["displayId", "subject", "statusName", "priorityName", "contactName", "branchName", "svcTypeName", "svcSubTypeName", "formName", "campaignName", "teamName", "assignedUserName", "createdAt", "updatedAt"],
                calls: ["callId", "queueStatus", "callStatusName", "callType", "eventType", "callerName", "phone", "branchName", "assignedUserName", "duration", "callDateFmt", "startTimeFmt", "endTimeFmt"]
            })[this.mainTab] || [];
        },
        recordFilterValue(record, field) {
            const aliases = {
                createdByName: ["createdByName", "creatorName", "created_by_name", "createdBy"],
                assignmentType: ["assignmentType", "assignment_type", "assignmentMode", "assignment_mode"],
                contactStatus: ["contactStatus", "contact_status", "queueStatus", "queue_status"],
                duration: ["durationSeconds", "duration_seconds", "duration", "callDuration"]
            };
            for (const key of aliases[field] || [field]) {
                const value = record?.[key];
                if (value !== undefined && value !== null && value !== "") {
                    if (typeof value === "object") return value.name || value.label || value.id || "";
                    if (field === "duration" && typeof value === "string" && value.includes(":")) {
                        const parts = value.split(":").map(Number);
                        if (parts.every(Number.isFinite)) return parts.reduce((total, part) => total * 60 + part, 0);
                    }
                    return value;
                }
            }
            return "";
        },

        get visibleRecords() {
            const query = this.recordFilter.trim().toLowerCase();
            const filters = this.localFilters[this.mainTab] || {};
            const filtered = this.currentRecords.filter((record) => {
                if (query && !JSON.stringify(record).toLowerCase().includes(query)) return false;
                for (const [key, value] of Object.entries(filters)) {
                    if (value === "" || value === null || value === undefined) continue;
                    if (key === "minDuration" || key === "maxDuration") {
                        const duration = Number(this.recordFilterValue(record, "duration"));
                        if (!Number.isFinite(duration)) return false;
                        if (key === "minDuration" && duration < Number(value)) return false;
                        if (key === "maxDuration" && duration > Number(value)) return false;
                        continue;
                    }
                    if (String(this.recordFilterValue(record, key)) !== String(value)) return false;
                }
                return true;
            });
            return this.sortRows(filtered, this.mainTab);
        },

        recordFilterOptions(field) {
            return [...new Set(this.currentRecords.map((record) => this.recordFilterValue(record, field)).filter((value) => value && value !== "-"))].sort();
        },

        get standardWebexLicenses() {
            return (this.webexLicenses || []).filter((license) => !this.isContactCenterLicense(license));
        },

        get contactCenterLicenses() {
            return (this.webexLicenses || []).filter((license) => this.isContactCenterLicense(license));
        },

        isContactCenterLicense(license) {
            return /contact\s*center/i.test(String(license?.name || license?.displayName || ""));
        },

        licenseUsageLabel(license) {
            const used = Number(license?.consumedUnits ?? (Number(license?.consumedByUsers || 0) + Number(license?.consumedByWorkspaces || 0)));
            const total = Number(license?.totalUnits);
            const consumed = Number.isFinite(used) ? used : 0;
            return Number.isFinite(total) && total > 0
                ? "Used " + consumed + " / " + total + " · Available " + Math.max(0, total - consumed)
                : "Used " + consumed + " · Total not reported";
        },

        get webexUsersWithAgentData() {
            const byEmail = new Map();
            for (const agent of this.wxccUsers || []) {
                const detail = agent?.user && typeof agent.user === "object" ? agent.user : agent;
                const email = String(agent.email || agent.emailAddress || agent.mail || agent.userName || agent.username || detail.email || detail.emailAddress || detail.userName || "").trim().toLowerCase();
                if (email) byEmail.set(email, agent);
            }
            return (this.webexUsers || []).map((identity) => {
                const identityEmail = Array.isArray(identity.emails)
                    ? (identity.emails.find((entry) => entry && entry.primary) || identity.emails[0])?.value
                    : (identity.email || identity.userName || "");
                const email = String(identityEmail || "").trim().toLowerCase();
                const agent = byEmail.get(email);
                if (!agent) return identity;
                const detail = agent?.user && typeof agent.user === "object" ? agent.user : agent;
                const site = agent.site || detail.site || {};
                const teams = agent.teamIds || agent.team_ids || agent.teams || detail.teamIds || detail.team_ids || detail.teams || [];
                return {
                    ...identity,
                    wxccUserId: agent.id || agent.userId || agent.wxccUserId || detail.id || detail.userId,
                    siteId: agent.siteId || agent.siteID || agent.site_id || site.id || detail.siteId || detail.site_id || "",
                    siteName: agent.siteName || agent.site_name || site.name || detail.siteName || "",
                    site,
                    teamIds: Array.isArray(teams) ? teams : (agent.team ? [agent.team] : (detail.team ? [detail.team] : [])),
                    teamName: agent.teamName || agent.team_name || agent.team?.name || detail.teamName || detail.team?.name || "",
                    active: agent.active ?? detail.active ?? identity.active,
                    contactCenterEnabled: agent.contactCenterEnabled ?? detail.contactCenterEnabled,
                    agentCapabilitiesEnabled: agent.agentCapabilitiesEnabled ?? detail.agentCapabilitiesEnabled,
                    supervisorCapabilitiesEnabled: agent.supervisorCapabilitiesEnabled ?? detail.supervisorCapabilitiesEnabled,
                    wxccAgent: agent,
                };
            });
        },

        get visibleAssignmentRules() {
            const query = this.ruleSearch.trim().toLowerCase();
            const filters = this.ruleFilters;
            const filtered = (this.assignmentRules || []).filter((rule) => {
                if (query && !JSON.stringify(rule).toLowerCase().includes(query)) return false;
                const branches = rule.branch_ids || rule.branchIds || rule.branches || (rule.branch_id ? [rule.branch_id] : []);
                const branchIds = (Array.isArray(branches) ? branches : [branches]).map((item) => typeof item === "string" ? item : (item?.id || item?.branch_id)).filter(Boolean);
                if (filters.branchIds.length && !filters.branchIds.some((id) => branchIds.includes(id))) return false;
                const categoryId = rule.category_id || rule.category?.id || rule.category || "";
                const typeId = rule.type_id || rule.type?.id || rule.type || "";
                const subtypeId = rule.subtype_id || rule.subtype?.id || rule.subtype || "";
                if (filters.categoryId && String(categoryId) !== filters.categoryId) return false;
                if (filters.typeId && String(typeId) !== filters.typeId) return false;
                if (filters.subtypeId && String(subtypeId) !== filters.subtypeId) return false;
                return true;
            });
            return this.sortRows(filtered, "rules");
        },

        get visibleFacebookForms() {
            const query = this.formSearch.trim().toLowerCase();
            const filtered = (this.facebookForms || []).filter((form) => {
                if (query && ![form.form_name, form.form_id, form.status, form.branch_id]
                    .some((value) => String(value || "").toLowerCase().includes(query))) return false;
                if (this.formFilters.branchId && String(form.branch_id || "") !== this.formFilters.branchId) return false;
                if (this.formFilters.status && String(form.status || "").toLowerCase() !== this.formFilters.status) return false;
                if (this.formFilters.enabled && String(Boolean(form.is_enabled ?? form.enabled)) !== this.formFilters.enabled) return false;
                return true;
            });
            return this.sortRows(filtered, "forms");
        },

        get filteredApiLogText() {
            const query = this.apiLogFilter.trim().toLowerCase();
            return this.apiLogText.split("\n").filter((line) => {
                if (query && !line.toLowerCase().includes(query)) return false;
                let event;
                try { event = JSON.parse(line); } catch (_) { return !this.apiLogMethodFilter && !this.apiLogOnlyErrors; }
                if (this.apiLogMethodFilter && String(event.method || "").toUpperCase() !== this.apiLogMethodFilter) return false;
                if (this.apiLogOnlyErrors && !(Number(event.status) >= 400 || (event.outcome && !["success", "ok"].includes(String(event.outcome).toLowerCase())))) return false;
                return true;
            }).join("\n");
        },

        get visibleUsers() {
            const rows = this.activeTab === "crm" ? this.crmUsers : this.webexUsersWithAgentData;
            const query = (this.filters[this.activeTab] || "").trim().toLowerCase();
            const filtered = rows.filter((user) => {
                const matchesText = !query ||
                    [this.userName(user), this.userEmail(user), this.crmUserId(user), user.id, user.userId]
                        .some((value) => String(value || "").toLowerCase().includes(query));
                if (!matchesText) return false;
                if (this.userStatusFilter) {
                    const crmRecord = this.crmUserRecord(user);
                    const status = this.activeTab === "crm"
                        ? String(crmRecord.active ?? crmRecord.status ?? "").toLowerCase()
                        : this.wxccAgentStatus(user).toLowerCase();
                    if (!status) return false;
                    const active = ["true", "active", "enabled", "1", "open"].includes(status);
                    const inactive = ["false", "inactive", "disabled", "0", "closed"].includes(status);
                    if (this.userStatusFilter === "active" && !active) return false;
                    if (this.userStatusFilter === "disabled" && !inactive) return false;
                }
                if (this.activeTab === "webex" && this.userSiteFilter && user.siteId !== this.userSiteFilter) return false;
                if (this.userTeamFilter) {
                    const ids = this.activeTab === "crm"
                        ? this.crmTeamIds(user)
                        : (Array.isArray(user.teamIds)
                            ? user.teamIds.map((item) => typeof item === "string" ? item : (item?.id || item?.teamId || item?.team_id || item?.team?.id))
                            : []);
                    if (!ids.map(String).includes(String(this.userTeamFilter))) return false;
                }
                if (this.activeTab === "crm") {
                    const record = this.crmUserRecord(user);
                    const profile = user?.agent_profile || {};
                    if (this.userAgentStatusFilter) {
                        const hasProfile = Boolean(profile.id);
                        const profileStatus = String(profile.active ?? profile.status ?? "").toLowerCase();
                        const agentActive = profile.active === true || ["true", "active", "online", "1"].includes(profileStatus);
                        if (this.userAgentStatusFilter === "has_profile" && !hasProfile) return false;
                        if (this.userAgentStatusFilter === "no_profile" && hasProfile) return false;
                        if (this.userAgentStatusFilter === "agent_active" && (!hasProfile || !agentActive)) return false;
                        if (this.userAgentStatusFilter === "agent_inactive" && (!hasProfile || agentActive)) return false;
                    }
                    if (this.userTypeFilter && String(record.type || "") !== this.userTypeFilter) return false;
                    if (this.userAccessGroupFilter && this.crmAccessGroupId(user) !== this.userAccessGroupFilter) return false;
                    if (this.userBranchFilter && !this.crmBranchIds(user).includes(this.userBranchFilter)) return false;
                    const updated = Date.parse(profile.updated_at || record.updated_at || record.created_at || "");
                    if (this.userUpdatedFrom && (!Number.isFinite(updated) || updated < Date.parse(this.userUpdatedFrom))) return false;
                    if (this.userUpdatedTo && (!Number.isFinite(updated) || updated > Date.parse(this.userUpdatedTo + "T23:59:59"))) return false;
                }
                if (this.activeTab === "webex") {
                    const agent = user.wxccAgent || user;
                    const agentProfile = agent.agentProfileId || agent.agent_profile_id || agent.agentProfile?.id || "";
                    const skillProfile = agent.skillProfileId || agent.skill_profile_id || agent.skillProfile?.id || "";
                    const isAgent = agent.agentCapabilitiesEnabled === true || agent.agent_capabilities_enabled === true;
                    const isSupervisor = agent.supervisorCapabilitiesEnabled === true || agent.supervisor_capabilities_enabled === true;
                    if (this.userRoleFilter === "agent" && !isAgent) return false;
                    if (this.userRoleFilter === "supervisor" && !isSupervisor) return false;
                    if (this.userDesktopProfileFilter && String(agentProfile) !== this.userDesktopProfileFilter) return false;
                    if (this.userSkillProfileFilter && String(skillProfile) !== this.userSkillProfileFilter) return false;
                    const contactCenterEnabled = user.contactCenterEnabled ?? agent.contactCenterEnabled;
                    if (this.userContactCenterFilter && (contactCenterEnabled === undefined || contactCenterEnabled === null || String(Boolean(contactCenterEnabled)) !== this.userContactCenterFilter)) return false;
                }
                return true;
            });
            return this.sortRows(filtered, "users");
        },


        userSortValue(user, field) {
            switch (field) {
                case "name": return this.userName(user);
                case "email": return this.userEmail(user);
                case "status": return this.activeTab === "crm" ? this.crmUserStatus(user) : this.wxccAgentStatus(user);
                case "agent_status": return this.activeTab === "crm" ? this.crmAgentStatus(user) : this.wxccAgentStatus(user);
                case "branch": return this.activeTab === "crm" ? this.crmBranchNames(user) : (user.siteName || user.site?.name || "");
                case "site": return user.siteName || user.site?.name || "";
                case "team": return this.activeTab === "crm" ? this.crmTeamNames(user) : this.webexTeamNames(user);
                case "created": return this.activeTab === "crm" ? (this.crmUserRecord(user).created_at || "") : (user.meta?.created || "");
                case "updated": return this.activeTab === "crm" ? (user.agent_profile?.updated_at || this.crmUserRecord(user).updated_at || "") : (user.meta?.lastModified || "");
                case "contact_center": return user.contactCenterEnabled === true ? "Enabled" : user.contactCenterEnabled === false ? "Disabled" : "";
                default: return user?.[field] ?? "";
            }
        },

        sortRows(rows, tab) {
            const sorts = this.tableSorts[tab] || [];
            if (!sorts.length) return rows;
            return [...rows].sort((left, right) => {
                for (const sort of sorts) {
                    const a = tab === "users" ? this.userSortValue(left, sort.field) : this.recordFilterValue(left, sort.field);
                    const b = tab === "users" ? this.userSortValue(right, sort.field) : this.recordFilterValue(right, sort.field);
                    const an = Number(a), bn = Number(b);
                    const aDate = typeof a === "string" && a.includes("T") ? Date.parse(a) : NaN;
                    const bDate = typeof b === "string" && b.includes("T") ? Date.parse(b) : NaN;
                    const cmp = Number.isFinite(aDate) && Number.isFinite(bDate) ? aDate - bDate :
                        (a !== "" && b !== "" && Number.isFinite(an) && Number.isFinite(bn) ? an - bn :
                        String(a ?? "").localeCompare(String(b ?? ""), undefined, { numeric: true, sensitivity: "base" }));
                    if (cmp) return sort.direction === "desc" ? -cmp : cmp;
                }
                return 0;
            });
        },

        toggleSort(tab, field) {
            if (tab === "users" && this.activeTab === "crm" && ["branch", "team"].includes(field) && !this.masterMenusLoaded && !this.masterMenusLoading) {
                this.ensureMasterMenus().catch((error) => { this.error = error.message || "Could not load CRM branch/team names"; });
            }
            const sorts = [...(this.tableSorts[tab] || [])];
            const index = sorts.findIndex((item) => item.field === field);
            if (index < 0) sorts.push({ field, direction: "asc" });
            else if (sorts[index].direction === "asc") sorts[index] = { field, direction: "desc" };
            else sorts.splice(index, 1);
            this.tableSorts[tab] = sorts;
        },

        sortLabel(tab, field) {
            const index = (this.tableSorts[tab] || []).findIndex((item) => item.field === field);
            if (index < 0) return "";
            return (index + 1) + (this.tableSorts[tab][index].direction === "asc" ? " ↑" : " ↓");
        },

        resetTableState(tab) {
            this.tableSorts[tab] = [];
            if (tab === "rules") {
                this.ruleSearch = "";
                this.ruleFilters = { branchIds: [], categoryId: "", typeId: "", subtypeId: "" };
            } else if (tab === "forms") {
                this.formSearch = "";
                this.formFilters = { branchId: "", status: "", enabled: "" };
                this.selectedFormIds = [];
            } else if (tab === "apilog") {
                this.apiLogFilter = "";
                this.apiLogMethodFilter = "";
                this.apiLogOnlyErrors = false;
            } else if (tab === "users") {
                this.userStatusFilter = this.activeTab === "crm" ? "active" : "";
                this.userAgentStatusFilter = this.activeTab === "crm" ? "has_profile" : "";
                this.userTypeFilter = "";
                this.userAccessGroupFilter = "";
                this.userRoleFilter = "";
                this.userDesktopProfileFilter = "";
                this.userSkillProfileFilter = "";
                this.userContactCenterFilter = "";
                this.userBranchFilter = this.userTeamFilter = this.userSiteFilter = "";
                this.userUpdatedFrom = this.userUpdatedTo = "";
                this.filters[this.activeTab] = "";
            } else if (["tickets", "leads", "calls"].includes(tab)) {
                this.recordFilter = "";
                this.localFilters[tab] = Object.fromEntries(Object.keys(this.localFilters[tab]).map((key) => [key, ""]));
                const defaults = {
                    tickets: { from_date: "", to_date: "", branch_ids: [], status_ids: ["275688a4-df41-4725-ae56-fd2deab9c1c9", "f38fafc3-bd3f-4dd0-ac6a-09dd7d51b6a0", "a1405c6e-50eb-4c65-a1ac-d2142c190bb0", "399a4f01-af8c-4272-8255-a3c9996066bf"] },
                    leads: { from_date: "", to_date: "", branch_ids: [] },
                    calls: { from_date: this.currentMonthStart(), to_date: "", branch_ids: [], statuses: ["open"] }
                };
                this.recordFilters[tab] = defaults[tab];
                if (tab === "tickets") this.selectedTicketIds = [];
                if (tab === "calls") this.selectedCallIds = [];
                void this.reloadRecords(tab);
            }
        },

        exportRowsCsv(rows, filename) {
            if (!rows?.length) return;
            const keys = [...new Set(rows.flatMap((row) => Object.keys(row).filter((key) => key !== "raw")))];
            const cell = (value) => '"' + (value == null ? "" : (typeof value === "object" ? JSON.stringify(value) : String(value))).replace(/"/g, '""') + '"';
            const csv = [keys.map(cell).join(",")].concat(rows.map((row) => keys.map((key) => cell(row[key])).join(","))).join("\r\n");
            const blob = new Blob(["\uFEFF", csv], { type: "text/csv;charset=utf-8" });
            const url = URL.createObjectURL(blob);
            const link = document.createElement("a");
            link.href = url; link.download = filename; document.body.appendChild(link); link.click(); link.remove();
            URL.revokeObjectURL(url);
        },

        exportRecordsCsv() { this.exportRowsCsv(this.visibleRecords, this.mainTab + ".csv"); },
        exportRulesCsv() { this.exportRowsCsv(this.visibleAssignmentRules, "assignment-rules.csv"); },
        exportFormsCsv() { this.exportRowsCsv(this.visibleFacebookForms, "facebook-forms.csv"); },
        exportApiLogCsv() { this.exportRowsCsv(this.filteredApiLogText.split("\n").filter(Boolean).map((line) => { try { return JSON.parse(line); } catch (_) { return { event: line }; } }), "api-log.csv"); },

        toggleRecordSelection(tab, id, checked) {
            const key = tab === "tickets" ? "selectedTicketIds" : "selectedCallIds";
            const selected = new Set(this[key]);
            if (checked) selected.add(id);
            else selected.delete(id);
            this[key] = [...selected];
        },

        selectVisibleRecords(tab, checked) {
            const key = tab === "tickets" ? "selectedTicketIds" : "selectedCallIds";
            const selected = new Set(this[key]);
            for (const record of this.visibleRecords) {
                if (checked) selected.add(record.id);
                else selected.delete(record.id);
            }
            this[key] = [...selected];
        },

        openBulkTicketModal() {
            if (!this.selectedTicketIds.length) return;
            this.bulkTicketModal = {
                open: true, running: false, batchSize: 100, clearAgentOnTeamChange: true,
                statusId: "", teamId: "", error: "",
                summary: "Ready to update " + this.selectedTicketIds.length + " ticket(s)."
            };
        },

        async submitBulkTicketUpdate() {
            const modal = this.bulkTicketModal;
            if (!modal.statusId && !modal.teamId) {
                modal.error = "Select a Target Status and/or Assigned Team.";
                return;
            }
            const parsedBatch = Math.floor(Number(modal.batchSize));
            if (!Number.isFinite(parsedBatch) || parsedBatch < 1) {
                modal.error = "Batch size must be at least 1.";
                return;
            }
            const batchSize = Math.min(500, parsedBatch);
            const ids = [...this.selectedTicketIds];
            modal.running = true;
            modal.error = "";
            let updated = 0;
            let failed = 0;
            try {
                for (let index = 0; index < ids.length; index += batchSize) {
                    const chunk = ids.slice(index, index + batchSize);
                    try {
                        await this.crmMutation("/api/crm/tickets/bulk", "POST", {
                            ids: chunk,
                            ...(modal.statusId ? { status_id: modal.statusId } : {}),
                            ...(modal.teamId ? { assigned_team_id: modal.teamId } : {}),
                            clear_agent_on_team_change: Boolean(modal.clearAgentOnTeamChange)
                        });
                        updated += chunk.length;
                    } catch (error) {
                        failed += chunk.length;
                        modal.error = error.message || "A ticket batch failed.";
                    }
                    modal.summary = "Processed " + Math.min(index + chunk.length, ids.length) + " of " + ids.length +
                        " — Updated: " + updated + ", Failed: " + failed;
                }
                if (updated > 0) {
                    this.selectedTicketIds = [];
                    await this.reloadRecords("tickets");
                }
            } catch (error) {
                modal.error = error.message || "Bulk ticket update failed.";
            } finally {
                modal.running = false;
            }
        },

        async loadCallEventOptions() {
            if (this.callEventOptionsCache) return this.callEventOptionsCache;
            if (this.callEventOptionsPromise) return this.callEventOptionsPromise;

            this.callEventOptionsPromise = this.loadJson("/api/crm/calls/event-options")
                .then((options) => {
                    const cached = {
                        event_names: Array.isArray(options.event_names) ? options.event_names : [],
                        outcomes: Array.isArray(options.outcomes) ? options.outcomes : [],
                    };
                    this.callEventOptionsCache = cached;
                    this.eventNameOptions = cached.event_names;
                    this.eventOutcomeOptions = cached.outcomes;
                    return cached;
                })
                .finally(() => {
                    this.callEventOptionsPromise = null;
                });
            return this.callEventOptionsPromise;
        },

        async openBulkCallModal() {
            if (!this.selectedCallIds.length) return;
            this.bulkCallModal = {
                open: true, running: false, linkContact: true, createIfMissingContact: false,
                firstName: "Refused", lastName: "Refused",
                genderId: "8bcb4464-c6c5-4bde-a5c9-e5c8b6541823",
                nationalityId: "989dfa4b-0c74-4d33-86c5-69e95b7fc835",
                createEvent: true, eventName: "consult_new_request",
                outcomeId: "f5740522-aecc-4913-a404-4fc37c9f7d23",
                error: "", summary: "Loading event names & outcomes..."
            };
            try {
                const options = await this.loadCallEventOptions();
                if (!this.eventNameOptions.some((item) => item.id === this.bulkCallModal.eventName)) {
                    this.bulkCallModal.eventName = options.event_names[0]?.id || "";
                }
                if (!this.eventOutcomeOptions.some((item) => item.id === this.bulkCallModal.outcomeId)) {
                    this.bulkCallModal.outcomeId = options.outcomes[0]?.id || "";
                }
                this.bulkCallModal.summary = "Ready to process " + this.selectedCallIds.length + " call(s).";
            } catch (error) {
                this.bulkCallModal.error = error.message || "Could not load event names and outcomes.";
            }
        },

        async submitBulkCallUpdate() {
            const modal = this.bulkCallModal;
            if (!modal.linkContact && !modal.createEvent) {
                modal.error = "Select at least one action (Link Contact or Create Event).";
                return;
            }
            if (modal.createEvent && !String(modal.eventName || "").trim()) {
                modal.error = "Please enter an Event Name.";
                return;
            }
            const ids = [...this.selectedCallIds];
            modal.running = true;
            modal.error = "";
            try {
                const result = await this.crmMutation("/api/crm/calls/bulk", "POST", {
                    ids,
                    link_contact: Boolean(modal.linkContact),
                    create_if_missing_contact: Boolean(modal.createIfMissingContact),
                    first_name: modal.firstName,
                    last_name: modal.lastName,
                    gender_id: modal.genderId,
                    nationality_id: modal.nationalityId,
                    create_event: Boolean(modal.createEvent),
                    event_name: modal.eventName,
                    outcome_id: modal.outcomeId
                });
                modal.summary = "Processed " + Number(result.processed || 0) + " of " + ids.length +
                    " — Linked: " + Number(result.linked || 0) +
                    ", Events: " + Number(result.events_created || 0) +
                    ", Failed: " + Number(result.failed || 0);
                const firstError = (result.errors || []).find((item) => item && item.error);
                if (firstError) modal.error = firstError.error;
                if (Number(result.linked || 0) > 0 || Number(result.events_created || 0) > 0) {
                    this.selectedCallIds = [];
                    await this.reloadRecords("calls");
                }
            } catch (error) {
                modal.error = error.message || "Bulk call update failed.";
            } finally {
                modal.running = false;
            }
        },

        async openRecordDetails(record) {
            this.detailModal = { open: true, title: "Call details", loading: false, data: record.raw || record, error: "" };
        },

        async openUserDetails(user) {
            this.detailModal = { open: true, title: "User details", loading: true, data: null, error: "" };
            try {
                this.detailModal.data = this.activeTab === "crm" ? user : await this.loadJson("/api/wxcc/users/" + encodeURIComponent(user.wxccUserId || user.id || user.userId));
            } catch (error) {
                this.detailModal.error = error.message || "Could not load user details";
            } finally { this.detailModal.loading = false; }
        },

        async deactivateCrmUser(user) {
            const id = this.crmUserId(user);
            if (!id || !window.confirm("Deactivate this CRM user?")) return;
            this.operationBusy = true;
            try {
                await this.crmMutation("/api/crm/users/" + encodeURIComponent(id), "PUT", { active: "inactive" });
                await this.loadTab("crm", true);
            } catch (error) { this.error = error.message || "CRM user deactivation failed"; }
            finally { this.operationBusy = false; }
        },

        async setCrmAgentOnline(user) {
            const profile = user?.agent_profile;
            const profileId = profile?.id;
            if (!profileId || !window.confirm("Set this CRM agent online?")) return;
            this.operationBusy = true;
            this.error = "";
            try {
                const record = this.crmUserRecord(user);
                await this.crmMutation("/api/crm/agent-profiles/" + encodeURIComponent(profileId), "POST", {
                    user_id: profile.user_id || record.id || this.crmUserId(user),
                    agent_id: profile.agent_id || record.email || null,
                    priline_number: profile.priline_number || null,
                    branch_id: profile.branch_id || this.crmBranchIds(user)[0] || null,
                    active: true,
                    role: profile.role || "agent"
                });
                await this.loadTab("crm", true);
            } catch (error) { this.error = error.message || "Could not set CRM agent online"; }
            finally { this.operationBusy = false; }
        },

        loadedTabs: {},
        currentMonthStart() {
            const now = new Date();
            const year = now.getFullYear();
            const month = String(now.getMonth() + 1).padStart(2, "0");
            return year + "-" + month + "-01";
        },

        async init() {
            if (!this.recordFilters.calls.from_date) {
                this.recordFilters.calls.from_date = this.currentMonthStart();
            }
            await this.loadTab("crm");
        },

        async ensureMasterMenus() {
            if (this.masterMenusLoaded || this.masterMenusLoading) return;
            this.masterMenusLoading = true;
            try {
                const menus = await this.loadJson("/api/crm/master-menus");
                this.masterMenus = menus || this.masterMenus;
                this.masterMenusLoaded = true;
            } finally {
                this.masterMenusLoading = false;
            }
        },

        async loadTab(tab, force = false) {
            if (this.loadedTabs[tab] && !force) return;
            this.loading = true;
            this.error = "";
            try {
                if (tab === "crm") {
                    const data = await this.loadJson("/api/crm/users");
                    this.crmUsers = Array.isArray(data.users) ? data.users : [];
                } else if (tab === "tickets" || tab === "leads" || tab === "calls") {
                    await this.loadRecordTab(tab);
                } else if (tab === "rules") {
                    const [rows] = await Promise.all([
                        this.loadJson("/api/crm/assignment-rules"),
                        this.ensureMasterMenus(),
                    ]);
                    this.assignmentRules = Array.isArray(rows) ? rows : [];
                } else if (tab === "forms") {
                    const [rows] = await Promise.all([
                        this.loadJson("/api/crm/facebook/forms"),
                        this.ensureMasterMenus(),
                    ]);
                    this.facebookForms = Array.isArray(rows) ? rows.map((form) => ({ ...form, _branchDraft: form.branch_id || "" })) : [];
                    this.selectedFormIds = [];
                } else if (tab === "apilog") {
                    const events = await this.loadJson("/api/crm/logs");
                    this.apiLogText = (Array.isArray(events) ? events : []).map((event) => JSON.stringify(event)).join("\n");
                } else if (tab === "webex") {
                    const [directory, inventory] = await Promise.all([
                        this.loadJson("/api/webex/users"),
                        this.loadJson("/api/wxcc/inventory"),
                    ]);
                    this.webexUsers = Array.isArray(directory.users) ? directory.users : [];
                    this.wxccUsers = Array.isArray(inventory.users) ? inventory.users : [];
                    this.wxccSites = Array.isArray(inventory.sites) ? inventory.sites : [];
                    this.wxccTeams = Array.isArray(inventory.teams) ? inventory.teams : [];
                    this.wxccSkillProfiles = Array.isArray(inventory.skill_profiles) ? inventory.skill_profiles : [];
                    this.wxccAgentProfiles = Array.isArray(inventory.agent_profiles) ? inventory.agent_profiles : [];
                    this.wxccMultimediaProfiles = Array.isArray(inventory.multimedia_profiles) ? inventory.multimedia_profiles : [];
                }
                if (!["tickets", "leads", "calls"].includes(tab)) this.loadedTabs[tab] = true;
            } catch (error) {
                this.error = error.message || "Could not load CRM Manager data";
            } finally {
                this.loading = false;
            }
        },


        lookupName(collection, id) {
            if (!id) return "-";
            const item = (this.masterMenus[collection] || []).find((entry) => entry.id === id);
            return item?.name || id;
        },

        fullName(person) {
            if (!person || typeof person !== "object") return "-";
            const name = [person.first_name, person.last_name].filter((part) => String(part || "").trim()).join(" ").trim();
            return name || person.display_name || person.name || "-";
        },

        fmtDate(value) {
            if (!value) return "-";
            const date = new Date(value);
            return Number.isNaN(date.getTime()) ? String(value) : date.toLocaleString("en-GB");
        },

        fmtDateOnly(value) {
            if (!value) return "-";
            const date = new Date(value);
            return Number.isNaN(date.getTime()) ? String(value) : date.toLocaleDateString("en-GB");
        },

        fmtTimeOnly(value) {
            if (!value) return "-";
            const date = new Date(value);
            return Number.isNaN(date.getTime()) ? String(value) : date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
        },

        fmtPhone(contact) {
            if (!contact) return "-";
            const phone = contact.phone || contact.mobile || "";
            if (!phone) return "-";
            const country = contact.country_code || "";
            return [country, phone].filter(Boolean).join(" ").trim();
        },

        normalizeTicket(ticket) {
            const branchName = ticket.branch?.name || this.lookupName("branches", ticket.branch_id);
            const deptName = ticket.department?.name || this.lookupName("departments", ticket.department_id);
            const teamName = ticket.assigned_team?.name || this.lookupName("teams", ticket.assigned_team_id);
            const contact = ticket.contact || {};
            return {
                raw: ticket, id: ticket.id, displayId: ticket.display_id || "-",
                subject: ticket.display_name || ticket.title || "-",
                statusName: ticket.status?.name || "-", priorityName: ticket.priority?.name || "-",
                patientName: this.fullName(contact), phone: this.fmtPhone(contact), uhid: contact.uhid || "-",
                branchName, deptName, teamName,
                typeName: ticket.type?.name || this.lookupName("types", ticket.type_id),
                subTypeName: ticket.sub_type?.name || this.lookupName("subtypes", ticket.sub_type_id),
                categoryName: ticket.category?.name || this.lookupName("categories", ticket.category_id),
                assignedUserName: this.fullName(ticket.assigned_user),
                createdByName: this.fullName(ticket.created_by),
                createdAt: this.fmtDate(ticket.created_at), updatedAt: this.fmtDate(ticket.updated_at),
            };
        },

        normalizeLead(lead) {
            const branchName = lead.branch?.name || this.lookupName("branches", lead.branch_id);
            const deptName = lead.department?.name || this.lookupName("departments", lead.department_id);
            const teamName = lead.assigned_team?.name || this.lookupName("teams", lead.assigned_team_id);
            const contact = lead.contact || {};
            const meta = lead.meta || {};
            const display = meta.display_data || {};
            return {
                raw: lead, id: lead.id, displayId: lead.display_id || "-",
                subject: lead.display_name || "-", statusName: lead.status?.name || "-",
                priorityName: lead.priority?.name || "-", contactName: this.fullName(contact),
                phone: this.fmtPhone(contact), email: contact.email || "-",
                branchName, deptName, teamName,
                svcTypeName: lead.svc_type?.name || "-", svcSubTypeName: lead.svc_sub_type?.name || "-",
                formName: meta.form_name || display.form_name || "-",
                campaignName: meta.campaign_name || display.campaign_name || "-",
                assignedUserName: this.fullName(lead.assigned_user),
                createdAt: this.fmtDate(lead.created_at), updatedAt: this.fmtDate(lead.updated_at),
            };
        },

        normalizeCall(call, queueStatus) {
            const contact = call.contact || {};
            const startTime = call.call_start_time || call.start_time || call.startTime || "";
            const endTime = call.call_end_time || call.end_time || call.endTime || "";
            const timestampsDiffer = Boolean((startTime || endTime) && (
                Number.isFinite(Date.parse(startTime)) && Number.isFinite(Date.parse(endTime))
                    ? Date.parse(startTime) !== Date.parse(endTime)
                    : String(startTime) !== String(endTime)
            ));
            return {
                raw: call, id: call.id, callId: call.call_id || "-",
                queueStatus, callStatusName: timestampsDiffer ? "Active" : (call.status?.name || call.status__name || "-"),
                callType: String(call.call_type || "-").trim() || "-",
                eventType: call.event_type || "-", callerName: this.fullName(contact) !== "-" ? this.fullName(contact) : this.fullName(call),
                phone: this.fmtPhone({ phone: call.phone || contact.phone, country_code: call.country_code || contact.country_code }),
                branchName: (typeof call.branch === "object" ? call.branch?.name : call.branch) || this.lookupName("branches", call.branch_id),
                assignedUserName: this.fullName(call.assigned_user),
                duration: call.call_duration || "00:00:00",
                callDateFmt: call.call_date ? this.fmtDateOnly(call.call_date) : this.fmtDate(startTime),
                startTimeFmt: this.fmtTimeOnly(startTime),
                endTimeFmt: this.fmtTimeOnly(endTime),
            };
        },

        async cancelRecordRequest(tab, request) {
            if (!request?.requestId) return;
            if (!request.cancelPromise) {
                request.cancelPromise = (async () => {
                    const response = await fetch("/api/crm/records/cancel", {
                        method: "POST", headers: { "Content-Type": "application/json" },
                        body: JSON.stringify({ request_id: request.requestId }), cache: "no-store",
                    });
                    if (!response.ok) throw new Error("Could not confirm cancellation of the previous CRM query");
                })().catch((error) => {
                    request.cancelPromise = null;
                    throw error;
                });
            }
            await request.cancelPromise;
        },

        async loadRecordTab(tab) {
            const filters = this.recordFilters[tab];
            const queryKey = JSON.stringify({
                from_date: filters.from_date || "",
                to_date: filters.to_date || "",
                branch_ids: (Array.isArray(filters.branch_ids) ? filters.branch_ids : String(filters.branch_ids || "").split(",")).map(String).sort(),
                status_ids: (Array.isArray(filters.status_ids) ? filters.status_ids : String(filters.status_ids || "").split(",")).map(String).sort(),
                statuses: (Array.isArray(filters.statuses) ? filters.statuses : String(filters.statuses || "").split(",")).map(String).sort(),
            });
            const active = this.recordRequests[tab];
            if (active && active.queryKey === queryKey) return;
            const generation = ++this.recordGenerations[tab];
            this.recordLoading[tab] = true;
            const previous = active;
            try {
                if (previous) await this.cancelRecordRequest(tab, previous);
                if (this.recordGenerations[tab] !== generation) return;
                await this.ensureMasterMenus();
                if (this.recordGenerations[tab] !== generation) return;
                const requestId = "crm-" + tab + "-" + generation + "-" + Date.now();
                this.recordRequests[tab] = { requestId, generation, queryKey };
                const params = new URLSearchParams({ request_id: requestId });
                if (filters.from_date) params.set("from_date", filters.from_date);
                if (filters.to_date) params.set("to_date", filters.to_date);
                const branches = Array.isArray(filters.branch_ids) ? filters.branch_ids : String(filters.branch_ids || "").split(",");
                const cleanBranches = branches.map((v) => String(v).trim()).filter(Boolean);
                if (cleanBranches.length) params.set("branch_ids", cleanBranches.join(","));
                const statuses = Array.isArray(filters.status_ids) ? filters.status_ids : String(filters.status_ids || "").split(",");
                const cleanStatuses = statuses.map((v) => String(v).trim()).filter(Boolean);
                if (cleanStatuses.length) params.set("status_ids", cleanStatuses.join(","));
                const callStatuses = Array.isArray(filters.statuses) ? filters.statuses : String(filters.statuses || "").split(",");
                const cleanCallStatuses = callStatuses.map((v) => String(v).trim()).filter(Boolean);
                if (cleanCallStatuses.length) params.set("statuses", cleanCallStatuses.join(","));
                const data = await this.loadJson("/api/crm/" + tab + "?" + params.toString());
                if (this.recordGenerations[tab] !== generation) return;
                const rows = Array.isArray(data.records) ? data.records : [];
                if (tab === "tickets") this.ticketRecords = rows.map((row) => this.normalizeTicket(row));
                else if (tab === "leads") this.leadRecords = rows.map((row) => this.normalizeLead(row));
                else this.callRecords = rows.map((row) => this.normalizeCall(row, row._queue_status || row.status?.name || "open"));
                if (tab === "tickets") {
                    const validIds = new Set(this.ticketRecords.map((record) => record.id));
                    this.selectedTicketIds = this.selectedTicketIds.filter((id) => validIds.has(id));
                } else if (tab === "calls") {
                    const validIds = new Set(this.callRecords.map((record) => record.id));
                    this.selectedCallIds = this.selectedCallIds.filter((id) => validIds.has(id));
                }
                this.loadedTabs[tab] = true;
            } catch (error) {
                if (this.recordGenerations[tab] !== generation || error.message === "CRM query was cancelled") return;
                throw error;
            } finally {
                if (this.recordGenerations[tab] === generation) {
                    this.recordRequests[tab] = null;
                    this.recordLoading[tab] = false;
                }
            }
        },

        async reloadRecords(tab) {
            if (tab !== "tickets" && tab !== "leads" && tab !== "calls") return;
            this.loadedTabs[tab] = false;
            this.loading = true;
            this.error = "";
            try { await this.loadTab(tab, true); }
            catch (error) { this.error = error.message || "Could not load CRM records"; }
            finally { this.loading = false; }
        },

        async generateCallsReport() {
            this.loading = true;
            this.error = "";
            this.callsReportFiles = [];
            try {
                const response = await fetch("/api/crm/calls/report", {
                    method: "POST",
                    headers: { "Content-Type": "application/json" },
                    body: "{}",
                    cache: "no-store",
                });
                const body = await response.json();
                if (!response.ok || body.success !== true) {
                    throw new Error(body?.error?.message || "Calls report generation failed");
                }
                const files = Array.isArray(body.data?.files) ? body.data.files : [];
                if (files.length === 0) throw new Error("CRM did not return a downloadable Calls report");
                this.callsReportFiles = files;
            } catch (error) {
                this.error = error.message || "Could not generate Calls report";
            } finally {
                this.loading = false;
            }
        },

        async clearSelectedCrmCache() {
            const available = ["master-menus", "assignment-rules", "call-event-options"];
            const selection = window.prompt(
                "Enter cache groups to clear, separated by commas:\n" + available.join(", "),
                available.join(", "),
            );
            if (selection === null) return;
            const groups = selection.split(",").map((item) => item.trim()).filter(Boolean);
            if (!groups.length || groups.some((group) => !available.includes(group))) {
                this.error = "Choose one or more valid CRM cache groups.";
                return;
            }
            await this.clearCrmCache(groups);
        },

        async clearCrmCache(groups = []) {
            if (this.cacheBusy) return;
            if (!window.confirm("Clear the saved CRM lookup cache? The next load will fetch fresh data from CRM.")) return;
            this.cacheBusy = true;
            try {
                await this.loadJson("/api/crm/cache/clear", {
                    method: "POST",
                    headers: { "Content-Type": "application/json" },
                    body: JSON.stringify({ groups }),
                });
                this.loadedTabs = {};
                this.masterMenusLoaded = false;
                this.callEventOptionsCache = null;
                this.callEventOptionsPromise = null;
                const tab = this.mainTab === "users" ? this.activeTab : this.mainTab;
                await this.loadTab(tab, true);
            } catch (error) {
                this.error = error.message || "Could not clear CRM cache";
            } finally {
                this.cacheBusy = false;
            }
        },

        async loadJson(path, options = {}) {
            const response = await fetch(path, { cache: "no-store", ...options });
            const body = await response.json();
            if (!response.ok || body.success !== true) {
                const message = body?.error?.message || "Backend request failed";
                throw new Error(message);
            }
            return body.data || {};
        },

        async refresh() {
            const tab = ["tickets", "leads"].includes(this.mainTab) ? this.mainTab : this.activeTab;
            await this.loadTab(tab, true);
        },

        async selectTab(tab) {
            this.activeTab = tab;
            this.selectedUserIds = [];
            this.userStatusFilter = tab === "crm" ? "active" : "";
            this.userAgentStatusFilter = tab === "crm" ? "has_profile" : "";
            await this.loadTab(tab);
        },

        async selectManagerTab(tab) {
            this.mainTab = tab;
            if (tab === "users") {
                await this.loadTab(this.activeTab);
            } else if (tab === "tickets" || tab === "leads" || tab === "calls") {
                this.recordFilter = "";
                await this.loadTab(tab);
            } else if (tab === "rules" || tab === "forms") {
                await this.loadTab(tab);
            } else if (tab === "apilog") {
                await this.loadTab("apilog", true);
            }
        },

        async openRuleDetails(rule) {
            if (!rule?.id) return;
            this.ruleDetail = await this.loadJson("/api/crm/assignment-rules/" + encodeURIComponent(rule.id));
            this.ruleRoutesJson = JSON.stringify(this.ruleDetail?.data?.routes || [], null, 2);
        },

        ruleSubtypes() {
            return (this.masterMenus.subtypes || []).filter((item) => !this.newRuleForm.type || item.type?.id === this.newRuleForm.type);
        },

        ruleCategories() {
            return (this.masterMenus.categories || []).filter((item) => {
                if (this.newRuleForm.subtype) return item.sub_type?.id === this.newRuleForm.subtype;
                if (this.newRuleForm.type) return item.sub_type?.type?.id === this.newRuleForm.type;
                return true;
            });
        },

        onRuleCategoryChange() {
            const item = (this.masterMenus.categories || []).find((entry) => entry.id === this.newRuleForm.category);
            if (!item) return;
            this.newRuleForm.type = item.sub_type?.type?.id || "";
            this.newRuleForm.subtype = item.sub_type?.id || "";
        },

        addRuleRoute() {
            this.newRuleForm.routes.push({ team_id: "", department: "ALL", priority: "ALL" });
        },

        removeRuleRoute(index) {
            if (this.newRuleForm.routes.length > 1) this.newRuleForm.routes.splice(index, 1);
        },

        async createAssignmentRule() {
            const form = this.newRuleForm;
            const routes = form.routes.filter((route) => route.team_id).map((route) => ({
                department: route.department || "ALL",
                priority: route.priority || "ALL",
                assignee_teams: route.team_id,
            }));
            if (!form.branchIds.length || !form.category || !form.type || !form.subtype || !routes.length) {
                this.error = "Select Branch, Category, Type, Sub Type, and at least one routed Team.";
                return;
            }
            this.error = "";
            try {
                await this.saveAssignmentRule({
                    routes, mode: "ticket", source: "ALL",
                    branch: form.branchIds.join(","),
                    type: form.type, subtype: form.subtype, category: form.category,
                });
                this.newRuleForm = { branchIds: [], category: "", type: "", subtype: "", routes: [{ team_id: "", department: "ALL", priority: "ALL" }] };
            } catch (error) {
                this.error = error.message || "Could not create Assignment Rule";
            }
        },

        async saveRuleDetailRoutes() {
            if (!this.ruleDetail?.data?.id && !this.ruleDetail?.id) return;
            try {
                const routes = JSON.parse(this.ruleRoutesJson);
                if (!Array.isArray(routes)) throw new Error("Routes must be a JSON array");
                const id = this.ruleDetail.data?.id || this.ruleDetail.id;
                await this.updateAssignmentRuleRoutes({ id }, routes);
            } catch (error) {
                this.error = error.message || "Could not update Assignment Rule routes";
            }
        },

        async saveAssignmentRule(payload) {
            const result = await this.sendMutation("/api/crm/assignment-rules", payload);
            await this.loadTab("rules", true);
            return result;
        },

        async updateAssignmentRuleRoutes(rule, routes) {
            await this.sendMutation("/api/crm/assignment-rules/" + encodeURIComponent(rule.id), { routes }, "PUT");
            await this.loadTab("rules", true);
            this.ruleDetail = null;
        },

        async toggleFacebookForm(form) {
            const nextEnabled = !Boolean(form.is_enabled);
            await this.sendMutation("/api/crm/facebook/forms/" + encodeURIComponent(form.form_id) + "/toggle-enabled", { is_enabled: nextEnabled }, "PATCH");
            form.is_enabled = nextEnabled;
        },

        async saveFacebookFormBranch(form) {
            await this.sendMutation("/api/crm/facebook/forms/" + encodeURIComponent(form.form_id) + "/branch", { branch_id: form._branchDraft || null }, "PATCH");
            form.branch_id = form._branchDraft || null;
        },

        toggleFormSelection(formId, checked) {
            const selected = new Set(this.selectedFormIds);
            if (checked) selected.add(formId);
            else selected.delete(formId);
            this.selectedFormIds = [...selected];
        },

        selectVisibleForms(checked) {
            const selected = new Set(this.selectedFormIds);
            for (const form of this.visibleFacebookForms) {
                if (checked) selected.add(form.form_id);
                else selected.delete(form.form_id);
            }
            this.selectedFormIds = [...selected];
        },

        async applyFacebookFormsBulk(action) {
            const targets = this.facebookForms.filter((form) => this.selectedFormIds.includes(form.form_id));
            if (!targets.length || !["enable", "disable", "branch"].includes(action)) return;
            if (!window.confirm("Apply this bulk operation to " + targets.length + " Facebook forms?")) return;
            this.operationBusy = true;
            this.error = "";
            const failures = [];
            let updated = 0;
            try {
                for (const form of targets) {
                    try {
                        if (action === "branch") {
                            const branchId = this.bulkFormBranchId || null;
                            await this.sendMutation("/api/crm/facebook/forms/" + encodeURIComponent(form.form_id) + "/branch", { branch_id: branchId }, "PATCH");
                            form.branch_id = branchId;
                            form._branchDraft = branchId || "";
                        } else {
                            const enabled = action === "enable";
                            await this.sendMutation("/api/crm/facebook/forms/" + encodeURIComponent(form.form_id) + "/toggle-enabled", { is_enabled: enabled }, "PATCH");
                            form.is_enabled = enabled;
                        }
                        updated += 1;
                    } catch (error) {
                        failures.push(form.form_name || form.form_id);
                    }
                }
                this.error = failures.length
                    ? "Bulk update: " + updated + " updated, " + failures.length + " failed (" + failures.join(", ") + ")."
                    : "Bulk update completed: " + updated + " forms updated.";
                this.selectedFormIds = [];
            } finally {
                this.operationBusy = false;
            }
        },

        crmUserRecord(entry) {
            return entry?.user && typeof entry.user === "object" ? entry.user : (entry || {});
        },

        crmUserId(entry) {
            return this.crmUserRecord(entry).id || entry?.id || entry?.userId || "";
        },

        crmProfileUser(entry) {
            return entry?.agent_profile?.user && typeof entry.agent_profile.user === "object"
                ? entry.agent_profile.user
                : {};
        },

        userName(user) {
            if (this.activeTab === "crm") {
                const record = this.crmUserRecord(user);
                const profileUser = this.crmProfileUser(user);
                const first = record.first_name || profileUser.first_name || "";
                const last = record.last_name || profileUser.last_name || "";
                const joined = [first, last].filter((part) => String(part).trim()).join(" ").trim();
                return joined || record.display_name || record.name || profileUser.display_name ||
                    profileUser.name || record.cognito_username || record.email || "—";
            }
            const scimName = user.name && typeof user.name === "object"
                ? [user.name.givenName, user.name.familyName].filter(Boolean).join(" ")
                : user.name;
            const name = user.displayName || scimName ||
                [user.firstName || user.givenName, user.lastName || user.familyName]
                    .filter(Boolean).join(" ");
            return name || user.userName || user.email || "—";
        },

        userEmail(user) {
            if (this.activeTab === "crm") {
                const record = this.crmUserRecord(user);
                const profileUser = this.crmProfileUser(user);
                return record.email || profileUser.email || record.ad_username || profileUser.ad_username || "";
            }
            if (typeof user.email === "string") return user.email;
            if (typeof user.emailAddress === "string") return user.emailAddress;
            if (Array.isArray(user.emails)) {
                const primary = user.emails.find((entry) => entry && entry.primary) || user.emails[0];
                return primary?.value || "";
            }
            return "";
        },

        crmBranchIds(entry) {
            const profileUser = this.crmProfileUser(entry);
            const mappings = Array.isArray(profileUser.branch_mappings) ? profileUser.branch_mappings : [];
            const ids = mappings.map((item) => item?.branch?.id || item?.branch_id).filter(Boolean);
            const profileBranchId = entry?.agent_profile?.branch_id;
            if (profileBranchId) ids.push(profileBranchId);
            return [...new Set(ids)];
        },

        crmTeamIds(entry) {
            const profileUser = this.crmProfileUser(entry);
            const teams = Array.isArray(profileUser.teams) ? profileUser.teams : [];
            return [...new Set(teams.map((item) => item?.team?.id || item?.team_id || item?.id).filter(Boolean))];
        },

        crmBranchNames(entry) {
            const profileUser = this.crmProfileUser(entry);
            const mappings = Array.isArray(profileUser.branch_mappings) ? profileUser.branch_mappings : [];
            const names = this.crmBranchIds(entry).map((id) =>
                (this.masterMenus.branches || []).find((item) => String(item.id) === String(id))?.name ||
                mappings.find((item) => String(item?.branch?.id || item?.branch_id) === String(id))?.branch?.name
            ).filter(Boolean);
            return [...new Set(names)].join(", ") || "—";
        },

        crmTeamNames(entry) {
            const teams = Array.isArray(this.crmProfileUser(entry).teams) ? this.crmProfileUser(entry).teams : [];
            const names = this.crmTeamIds(entry).map((id) =>
                (this.masterMenus.teams || []).find((item) => String(item.id) === String(id))?.name ||
                teams.find((item) => String(item?.team?.id || item?.team_id || item?.id) === String(id))?.team?.name
            ).filter(Boolean);
            return [...new Set(names)].join(", ") || "—";
        },

        webexTeamNames(user) {
            const ids = Array.isArray(user?.teamIds) ? user.teamIds.map((item) =>
                typeof item === "string" ? item : (item?.id || item?.teamId || item?.team_id || item?.team?.id)
            ).filter(Boolean) : [];
            const names = ids.map((id) => this.wxccTeams.find((team) => String(team.id) === String(id))?.name || user?.teamName || "").filter(Boolean);
            return [...new Set(names)].join(", ") || user?.teamName || "";
        },

        crmUserStatus(entry) {
            const value = this.crmUserRecord(entry).active ?? this.crmUserRecord(entry).status;
            if (typeof value === "boolean") return value ? "Active" : "Disabled";
            return String(value || "—");
        },

        crmAgentStatus(entry) {
            const profile = entry?.agent_profile;
            if (!profile?.id) return "No profile";
            const value = profile.active ?? profile.status;
            if (typeof value === "boolean") return value ? "Active" : "Disabled";
            return String(value || "—");
        },

        crmAccessGroupId(entry) {
            const record = this.crmUserRecord(entry);
            const access = Array.isArray(record.user_accesses) ? record.user_accesses[0] : null;
            return access?.access_group?.id || access?.access_group_id || "";
        },

        get crmUserTypes() {
            return [...new Set((this.crmUsers || []).map((entry) => this.crmUserRecord(entry).type).filter(Boolean))].sort();
        },

        get crmAccessGroups() {
            const groups = new Map();
            for (const entry of this.crmUsers || []) {
                const accesses = this.crmUserRecord(entry).user_accesses;
                if (!Array.isArray(accesses)) continue;
                for (const access of accesses) {
                    const id = access?.access_group?.id || access?.access_group_id;
                    if (id) groups.set(id, access?.access_group?.name || id);
                }
            }
            return [...groups.entries()].map(([id, name]) => ({ id, name })).sort((a, b) => a.name.localeCompare(b.name));
        },

        crmBranchNames(entry) {
            const profileUser = this.crmProfileUser(entry);
            const names = (profileUser.branch_mappings || []).map((item) => item?.branch?.name || this.lookupName("branches", item?.branch_id || item?.branch?.id)).filter(Boolean);
            const profileBranchId = entry?.agent_profile?.branch_id;
            if (profileBranchId) names.push(this.lookupName("branches", profileBranchId));
            return [...new Set(names)].join(", ") || "—";
        },

        crmTeamNames(entry) {
            const profileUser = this.crmProfileUser(entry);
            return [...new Set((profileUser.teams || []).map((item) => item?.team?.name || this.lookupName("teams", item?.team_id || item?.team?.id)).filter(Boolean))].join(", ") || "—";
        },

        crmBranchTeam(entry) {
            const branch = this.crmBranchNames(entry);
            const team = this.crmTeamNames(entry);
            return [branch !== "—" ? branch : "", team !== "—" ? team : ""].filter(Boolean).join(", ") || "—";
        },

        async openCrmCreateUser() {
            this.crmUserModal = {
                ...this.crmUserModal, open: true, mode: "create", saving: false, completed: false, error: "", steps: [],
                agentProfileId: "", originalAccessGroupId: "",
                form: {
                    first_name: "", last_name: "", email: "", phone: "",
                    country_code: "+966", type: "user", accessGroupId: "",
                    branchIds: [], teamIds: [], cognito_username: "", cognito_password: "",
                    also_create_agent: true, priline: "", agentActive: true, agentRole: "agent",
                    create_webex: true, license_ids: []
                }
            };
            try {
                const data = await this.loadJson("/api/webex/licenses");
                this.webexLicenses = Array.isArray(data.licenses) ? data.licenses : [];
                this.loadedTabs.webexLicenses = true;
            } catch (error) {
                this.crmUserModal.error = "Could not load Webex licenses. You can still create a CRM-only user: " + error.message;
            }
        },

        openCrmEditUser(entry) {
            const user = this.crmUserRecord(entry);
            const profile = entry?.agent_profile || {};
            this.crmUserModal = {
                ...this.crmUserModal,
                open: true,
                mode: "edit",
                saving: false,
                completed: false,
                error: "",
                steps: [],
                agentProfileId: profile.id || "",
                originalAccessGroupId: this.crmAccessGroupId(entry),
                form: {
                    id: user.id || "",
                    first_name: user.first_name || "",
                    last_name: user.last_name || "",
                    email: user.email || user.ad_username || "",
                    phone: user.phone || "",
                    country_code: user.country_code || "+966",
                    type: user.type || "user",
                    accessGroupId: this.crmAccessGroupId(entry),
                    branchIds: this.crmBranchIds(entry),
                    teamIds: this.crmTeamIds(entry),
                    cognito_username: user.cognito_username || "",
                    cognito_password: "",
                    also_create_agent: Boolean(profile.id),
                    priline: profile.priline_number || "",
                    agentActive: Boolean(profile.active),
                    agentRole: profile.role || "agent",
                    create_webex: false, license_ids: []
                }
            };
        },

        buildCrmUserPayload(form, includeAccessGroup = true) {
            const email = String(form.email || "").trim();
            const payload = {
                first_name: String(form.first_name || "").trim(),
                last_name: String(form.last_name || "").trim(),
                phone: String(form.phone || "").trim(),
                email,
                branch_id: Array.isArray(form.branchIds) ? form.branchIds : [],
                team_id: Array.isArray(form.teamIds) ? form.teamIds : [],
                ad_username: email,
                cognito_username: String(form.cognito_username || "").trim() || null,
                also_create_agent: Boolean(form.also_create_agent),
                country_code: String(form.country_code || "+966").trim() || "+966",
                type: String(form.type || "user").trim() || "user",
                agent_profile: {
                    agent_id: form.also_create_agent ? email : null,
                    priline_number: String(form.priline || "").trim() || null
                }
            };
            if (includeAccessGroup && form.accessGroupId) payload.crm_access_group_id = form.accessGroupId;
            const password = String(form.cognito_password || "").trim();
            if (password) payload.cognito_password = password;
            return payload;
        },

        async crmMutation(path, method, payload) {
            const response = await fetch(path, {
                method,
                headers: { "Content-Type": "application/json" },
                body: payload === undefined ? undefined : JSON.stringify(payload),
                cache: "no-store"
            });
            const result = await response.json();
            if (!response.ok || result.success !== true) {
                throw new Error(result?.error?.message || result?.message || "CRM user operation failed");
            }
            return result.data || {};
        },

        async saveCrmUser() {
            const modal = this.crmUserModal;
            const form = modal.form;
            if (modal.completed) return;
            if (!form.first_name.trim() || !form.last_name.trim() || !form.email.trim() || !form.phone.trim()) {
                modal.error = "First name, last name, email and phone are required.";
                return;
            }
            if (modal.mode === "create" && !form.accessGroupId) {
                modal.error = "Select a CRM access group.";
                return;
            }
            modal.saving = true;
            modal.completed = false;
            modal.error = "";
            modal.steps = [];
            let partialLicenseAssignment = false;
            try {
                if (modal.mode === "create" && form.create_webex) {
                    const webex = await this.sendMutation("/api/webex/users/create", {
                        full_name: [form.first_name.trim(), form.last_name.trim()].join(" "),
                        email: form.email.trim(),
                    });
                    modal.steps.push({ label: "Webex organization identity", status: webex.already_exists ? "already exists" : "success" });
                    if (Array.isArray(form.license_ids) && form.license_ids.length) {
                        const licenseResult = await this.sendMutation("/api/webex/users/licenses", {
                            email: form.email.trim(), license_ids: form.license_ids,
                        });
                        modal.steps.push({ label: "Webex license assignment", status: licenseResult.partial_success ? "partial" : "success" });
                        partialLicenseAssignment = licenseResult.partial_success === true;
                    }
                }

                const payload = this.buildCrmUserPayload(form, modal.mode === "create" || form.accessGroupId !== modal.originalAccessGroupId);
                if (modal.mode === "create") {
                    await this.crmMutation("/api/crm/users", "POST", payload);
                    modal.steps.push({ label: "CRM user", status: "success" });
                    // Prevent a duplicate CRM POST if the subsequent list refresh fails.
                    modal.completed = true;
                } else {
                    const current = this.crmUsers.find((entry) => this.crmUserRecord(entry).id === form.id);
                    await this.crmMutation("/api/crm/users/" + encodeURIComponent(form.id), "PUT", payload);
                    if (form.also_create_agent && modal.agentProfileId) {
                        const profile = current?.agent_profile || {};
                        await this.crmMutation("/api/crm/agent-profiles/" + encodeURIComponent(modal.agentProfileId), "POST", {
                            user_id: profile.user_id || form.id,
                            agent_id: form.email.trim() || null,
                            priline_number: form.priline.trim() || null,
                            branch_id: profile.branch_id || form.branchIds[0] || null,
                            active: Boolean(form.agentActive),
                            role: profile.role || form.agentRole || "agent"
                        });
                    }
                }
                await this.loadTab("crm", true);
                if (modal.mode === "create" && form.create_webex && this.loadedTabs.webex) await this.loadTab("webex", true);
                if (partialLicenseAssignment) {
                    modal.completed = true;
                    modal.error = "CRM and Webex users were created, but license assignment partially succeeded. Verify the assigned products in Control Hub before closing.";
                } else {
                    modal.open = false;
                }
            } catch (error) {
                modal.error = error.message || "CRM/Webex user save failed";
                if (modal.steps.length) modal.error = "Partial provisioning: " + modal.error + " Review completed steps before retrying.";
            } finally {
                modal.saving = false;
            }
        },

        openCrmBulkUpdate() {
            if (!this.selectedUserIds.length) return;
            this.crmBulkModal = {
                open: true, running: false, error: "",
                summary: this.selectedUserIds.length + " CRM users selected.",
                applyUserStatus: false, userStatus: "active",
                applyAgentStatus: false, agentStatus: true,
                removeCognito: false, syncEmailIdentity: false,
                applyAccessGroup: false, accessGroupId: "",
                applyBranches: false, branchMode: "replace", branchIds: [],
                applyTeams: false, teamMode: "replace", teamIds: []
            };
        },

        async applyCrmBulkUpdate() {
            const modal = this.crmBulkModal;
            if (!modal.applyUserStatus && !modal.applyAgentStatus && !modal.removeCognito && !modal.syncEmailIdentity && !modal.applyAccessGroup && !modal.applyBranches && !modal.applyTeams) {
                modal.error = "Select at least one field to update.";
                return;
            }
            if (modal.applyAccessGroup && !modal.accessGroupId) {
                modal.error = "Select a CRM access group.";
                return;
            }
            const targets = this.crmUsers.filter((entry) => this.selectedUserIds.includes(this.crmUserId(entry)));
            const updates = [];
            for (const entry of targets) {
                const user = this.crmUserRecord(entry);
                const profile = entry.agent_profile || {};
                const email = user.email || user.ad_username || "";
                const userUpdate = {};
                if (modal.applyAccessGroup || modal.applyBranches || modal.applyTeams) {
                    const currentBranches = this.crmBranchIds(entry);
                    const currentTeams = this.crmTeamIds(entry);
                    const nextBranches = modal.applyBranches
                        ? (modal.branchMode === "append" ? [...new Set([...currentBranches, ...modal.branchIds])] : modal.branchIds)
                        : currentBranches;
                    const nextTeams = modal.applyTeams
                        ? (modal.teamMode === "append" ? [...new Set([...currentTeams, ...modal.teamIds])] : modal.teamIds)
                        : currentTeams;
                    const form = {
                        first_name: user.first_name || "",
                        last_name: user.last_name || "",
                        email,
                        phone: user.phone || "",
                        country_code: user.country_code || "+966",
                        type: user.type || "user",
                        accessGroupId: modal.applyAccessGroup ? modal.accessGroupId : this.crmAccessGroupId(entry),
                        branchIds: nextBranches,
                        teamIds: nextTeams,
                        cognito_username: user.cognito_username || "",
                        also_create_agent: Boolean(profile.id),
                        priline: profile.priline_number || ""
                    };
                    Object.assign(userUpdate, this.buildCrmUserPayload(
                        form,
                        modal.applyAccessGroup && modal.accessGroupId !== this.crmAccessGroupId(entry)
                    ));
                }
                if (modal.applyUserStatus) userUpdate.active = modal.userStatus;
                if (modal.removeCognito) {
                    userUpdate.cognito_username = null;
                    userUpdate.cognito_password = null;
                }
                const item = { user_id: this.crmUserId(entry) };
                if (Object.keys(userUpdate).length) item.user_update = userUpdate;
                if ((modal.applyAgentStatus || modal.syncEmailIdentity) && profile.id) {
                    item.agent_profile_id = profile.id;
                    item.agent_profile_update = {
                        user_id: profile.user_id || user.id,
                        agent_id: modal.syncEmailIdentity ? (email || null) : (profile.agent_id || email || null),
                        priline_number: profile.priline_number || null,
                        branch_id: profile.branch_id || this.crmBranchIds(entry)[0] || null,
                        active: modal.applyAgentStatus ? Boolean(modal.agentStatus) : Boolean(profile.active),
                        role: profile.role || "agent"
                    };
                }
                updates.push(item);
            }
            modal.running = true;
            modal.error = "";
            modal.summary = "Updating " + updates.length + " CRM users…";
            try {
                const result = await this.crmMutation("/api/crm/users/bulk", "POST", { updates });
                const updated = Number(result.updated || 0);
                const failed = Number(result.failed || 0);
                modal.summary = "Processed " + updates.length + " users — Updated: " + updated + ", Failed: " + failed;
                const firstFailure = (result.results || []).find((item) => item && item.success === false);
                if (firstFailure) modal.error = "User " + firstFailure.user_id + ": " + (firstFailure.errors || []).join("; ");
                if (updated > 0) {
                    this.selectedUserIds = [];
                    await this.loadTab("crm", true);
                }
            } catch (error) {
                modal.error = error.message || "CRM bulk update failed";
            } finally {
                modal.running = false;
            }
        },

        wxccAgentStatus(user) {
            for (const key of ["active", "isActive", "enabled"]) {
                const value = user?.[key];
                if (typeof value === "boolean") return value ? "Active" : "Disabled";
                if (typeof value === "string") {
                    const normalized = value.trim().toLowerCase();
                    if (["false", "inactive", "disabled", "0"].includes(normalized)) return "Disabled";
                    if (["true", "active", "enabled", "1"].includes(normalized)) return "Active";
                }
            }
            return user?.status || user?.agentStatus || "—";
        },

        wxccSiteTeam(user) {
            const siteId = user?.siteId || user?.siteID || user?.site_id || "";
            const site = (this.wxccSites || []).find((item) => item.id === siteId || item.siteId === siteId);
            const siteName = user?.siteName || user?.site?.name || site?.name || site?.siteName || siteId;
            const rawTeams = Array.isArray(user?.teamIds) ? user.teamIds : (Array.isArray(user?.teams) ? user.teams : []);
            const teams = rawTeams.map((item) => {
                const id = typeof item === "string" ? item : (item?.id || item?.teamId || item?.team_id || item?.team?.id || "");
                const match = (this.wxccTeams || []).find((team) => team.id === id || team.teamId === id);
                return (typeof item === "object" && (item?.name || item?.teamName || item?.team?.name)) || match?.name || match?.teamName || id;
            }).filter(Boolean);
            if (!teams.length && (user?.teamName || user?.team?.name)) teams.push(user.teamName || user.team.name);
            return [siteName, ...teams].filter(Boolean).join(" / ") || "—";
        },




        async openWxccEdit(user) {
            this.operationError = "";
            this.operationUnknown = false;
            this.wxccEditLoading = true;
            this.wxccEditOpen = true;
            try {
                const detail = await this.loadJson("/api/wxcc/users/" + encodeURIComponent(user.wxccUserId || user.id || user.userId));
                this.wxccEditForm = {
                    user_id: detail.id || user.wxccUserId || user.id || user.userId || "",
                    site_id: detail.siteId || "",
                    team_ids: Array.isArray(detail.teamIds) ? [...detail.teamIds] : [],
                    original_team_ids: Array.isArray(detail.teamIds) ? [...detail.teamIds] : [],
                    skill_profile_id: detail.skillProfileId || "",
                    agent_profile_id: detail.agentProfileId || "",
                    multimedia_profile_id: detail.multimediaProfileId || "",
                    contact_center_enabled: detail.contactCenterEnabled === true,
                    agent_capabilities_enabled: detail.agentCapabilitiesEnabled === true,
                    supervisor_capabilities_enabled: detail.supervisorCapabilitiesEnabled === true,
                };
            } catch (error) {
                this.operationError = error.message || "Could not load full WxCC user details";
            } finally {
                this.wxccEditLoading = false;
            }
        },

        async saveWxccUser() {
            this.operationError = "";
            const payload = { user_id: this.wxccEditForm.user_id };
            const teamIds = Array.isArray(this.wxccEditForm.team_ids) ? this.wxccEditForm.team_ids : [];
            const originalTeamIds = Array.isArray(this.wxccEditForm.original_team_ids) ? this.wxccEditForm.original_team_ids : [];
            const normalizeIds = (ids) => ids.map((id) => String(id)).sort();
            if (JSON.stringify(normalizeIds(teamIds)) !== JSON.stringify(normalizeIds(originalTeamIds))) {
                payload.team_ids = teamIds;
            }
            for (const key of ["site_id", "skill_profile_id", "agent_profile_id", "multimedia_profile_id"]) {
                const value = String(this.wxccEditForm[key] || "").trim();
                if (value) payload[key] = value;
            }
            payload.contact_center_enabled = Boolean(this.wxccEditForm.contact_center_enabled);
            payload.agent_capabilities_enabled = Boolean(this.wxccEditForm.agent_capabilities_enabled);
            payload.supervisor_capabilities_enabled = Boolean(this.wxccEditForm.supervisor_capabilities_enabled);

            if (payload.agent_capabilities_enabled) {
                if (!String(this.wxccEditForm.site_id || "").trim()) {
                    this.operationError = "Select a Site before enabling Agent Capabilities.";
                    return;
                }
                if (!teamIds.length || teamIds.some((id) => !String(id || "").trim())) {
                    this.operationError = "Select at least one Team before enabling Agent Capabilities.";
                    return;
                }
                if (!String(this.wxccEditForm.agent_profile_id || "").trim()) {
                    this.operationError = "Select an Agent Profile before enabling Agent Capabilities.";
                    return;
                }
            }

            this.operationBusy = true;
            try {
                await this.sendMutation("/api/wxcc/users/update", payload);
                await this.refresh();
                this.wxccEditOpen = false;
            } catch (error) {
                this.operationUnknown = Boolean(error.outcomeUnknown);
                this.operationError = error.message || "WxCC user update failed";
            } finally {
                this.operationBusy = false;
            }
        },

        openLicenses(user) {
            this.operationError = "";
            this.operationUnknown = false;
            this.licenseUserEmail = this.userEmail(user);
            this.selectedLicenseIds = [];
            this.licenseResultText = "";
            this.licenseOpen = true;
        },

        async assignWebexLicenses() {
            this.operationBusy = true;
            this.operationError = "";
            try {
                const result = await this.sendMutation("/api/webex/users/licenses", {
                    email: this.licenseUserEmail,
                    license_ids: this.selectedLicenseIds,
                });
                await this.refresh();
                this.licenseResultText = result.partial_success ? "License assignment partially succeeded. Verify assigned products in Control Hub." : "License assignment request accepted. Verify assigned products in Control Hub.";
                this.error = result.partial_success
                    ? "Webex license assignment partially succeeded (HTTP 206). Review the response and verify the user's licenses."
                    : "Webex license assignment request accepted. Verify the assigned licenses in Control Hub; the catalog refresh does not confirm per-user assignment.";
                this.licenseOpen = Boolean(result.partial_success);
            } catch (error) {
                this.operationUnknown = Boolean(error.outcomeUnknown);
                this.operationError = error.message || "Webex license assignment failed";
            } finally {
                this.operationBusy = false;
            }
        },


        addOperationStep(label, status) {
            const index = this.operationSteps.findIndex((step) => step.label === label);
            const item = { label, status };
            if (index >= 0) this.operationSteps.splice(index, 1, item);
            else this.operationSteps.push(item);
        },

        async applyWxccProvision(payload) {
            const inventory = await this.loadJson("/api/wxcc/inventory");
            const target = (inventory.users || []).find((user) =>
                this.userEmail(user).toLowerCase() === payload.email.toLowerCase()
            );
            if (!target) return false;
            const userId = target.id || target.userId;
            if (!userId) throw new Error("WxCC returned a user without an ID");
            const detail = await this.loadJson("/api/wxcc/users/" + encodeURIComponent(userId));
            await this.sendMutation("/api/wxcc/users/update", {
                user_id: userId,
                site_id: payload.site_id,
                team_ids: payload.team_ids || [],
                skill_profile_id: payload.skill_profile_id,
                agent_profile_id: payload.agent_profile_id,
                multimedia_profile_id: payload.multimedia_profile_id,
                contact_center_enabled: true,
                agent_capabilities_enabled: true,
                supervisor_capabilities_enabled: detail.supervisorCapabilitiesEnabled === true,
            });
            return true;
        },

        async checkWxccSync() {
            if (!this.pendingWxccProvision) return;
            this.operationBusy = true;
            this.operationError = "";
            try {
                const complete = await this.applyWxccProvision(this.pendingWxccProvision);
                if (complete) {
                    this.addOperationStep("WxCC agent provisioning", "success");
                    this.pendingWxccProvision = null;
                    await this.refresh();
                    this.operationError = "";
                    this.createOpen = false;
                } else {
                    this.addOperationStep("WxCC agent provisioning", "pending");
                    this.operationError = "The Contact Center user has not appeared yet. License synchronization can take about 30 seconds; check again later.";
                }
            } catch (error) {
                this.operationError = error.message || "WxCC provisioning could not be completed";
            } finally {
                this.operationBusy = false;
            }
        },


        toggleAllVisible(checked) {
            const ids = this.visibleUsers.map((user) => this.activeTab === "crm" ? this.crmUserId(user) : (user.id || user.userId)).filter(Boolean);
            if (checked) {
                this.selectedUserIds = Array.from(new Set([...this.selectedUserIds, ...ids]));
            } else {
                this.selectedUserIds = this.selectedUserIds.filter((id) => !ids.includes(id));
            }
        },

        openBulkEdit() {
            this.operationUnknown = false;
            this.bulkTargetTab = this.activeTab;
            this.bulkResults = [];
            this.operationError = "";
            this.bulkForm = {
                apply_first_name: false, first_name: "",
                apply_last_name: false, last_name: "",
                apply_display_name: false, display_name: "",
                apply_title: false, title: "",
                apply_site_id: false, site_id: "",
                apply_team_ids: false, team_ids: [],
                apply_skill_profile_id: false, skill_profile_id: "",
                apply_agent_profile_id: false, agent_profile_id: "",
                apply_multimedia_profile_id: false, multimedia_profile_id: "",
                apply_contact_center_enabled: false, contact_center_enabled: true,
                apply_agent_capabilities_enabled: false, agent_capabilities_enabled: true,
                apply_supervisor_capabilities_enabled: false, supervisor_capabilities_enabled: false,
            };
            this.bulkEditOpen = true;
        },

        async runBulkUpdate() {
            const fields = this.bulkTargetTab === "webex"
                ? ["first_name", "last_name", "display_name", "title"].filter((key) => this.bulkForm["apply_" + key] && String(this.bulkForm[key]).trim())
                : ["site_id", "skill_profile_id", "agent_profile_id", "multimedia_profile_id", "team_ids", "contact_center_enabled", "agent_capabilities_enabled", "supervisor_capabilities_enabled"].filter((key) => this.bulkForm["apply_" + key]);
            if (!fields.length) {
                this.operationError = "Select at least one field and provide a value.";
                return;
            }
            this.operationBusy = true;
            this.operationError = "";
            this.bulkResults = [];
            const ids = [...this.selectedUserIds];
            try {
                for (const user_id of ids) {
                    const payload = { user_id };
                    for (const key of fields) {
                        payload[key] = Array.isArray(this.bulkForm[key])
                            ? [...this.bulkForm[key]]
                            : this.bulkForm[key];
                    }
                    try {
                        await this.sendMutation(
                            this.bulkTargetTab === "webex" ? "/api/webex/users/update" : "/api/wxcc/users/update",
                            payload
                        );
                        this.bulkResults.push({ user_id, status: "success", message: "" });
                    } catch (error) {
                        const message = error.message || "Update failed";
                        this.bulkResults.push({
                            user_id,
                            status: message.toLowerCase().includes("unknown") ? "unknown" : "failed",
                            message,
                        });
                    }
                }
                await this.refresh();
            } finally {
                this.operationBusy = false;
            }
        },

        async bulkSetWebexStatus(active) {
            if (!window.confirm("Apply this status change to " + this.selectedUserIds.length + " Webex users?")) return;
            this.operationBusy = true;
            this.error = "";
            const ids = [...this.selectedUserIds];
            this.bulkResults = [];
            try {
                for (const user_id of ids) {
                    try {
                        await this.sendMutation("/api/webex/users/status", { user_id, active });
                        this.bulkResults.push({ user_id, status: "success", message: "" });
                    } catch (error) {
                        const message = error.message || "Status update failed";
                        this.bulkResults.push({
                            user_id,
                            status: message.toLowerCase().includes("unknown") ? "unknown" : "failed",
                            message,
                        });
                    }
                }
                await this.refresh();
                this.bulkTargetTab = "webex";
                this.bulkEditOpen = true;
            } finally {
                this.operationBusy = false;
            }
        },

        async openCreate() {
            this.operationError = "";
            if (!this.loadedTabs.webexLicenses) {
                try {
                    const data = await this.loadJson("/api/webex/licenses");
                    this.webexLicenses = Array.isArray(data.licenses) ? data.licenses : [];
                    this.loadedTabs.webexLicenses = true;
                } catch (error) {
                    this.operationError = "Could not load Webex licenses: " + error.message;
                }
            }
            this.operationUnknown = false;
            this.createForm = { full_name: "", email: "", assign_licenses: false, license_ids: [], provision_wxcc: false, site_id: "", team_ids: [], skill_profile_id: "", agent_profile_id: "", multimedia_profile_id: "" };
            this.operationSteps = [];
            this.pendingWxccProvision = null;
            this.licenseResultText = "";
            this.createOpen = true;
        },

        openEdit(user) {
            this.operationError = "";
            this.operationUnknown = false;
            this.editForm = {
                user_id: user.id || "",
                first_name: user.name?.givenName || "",
                last_name: user.name?.familyName || "",
                display_name: user.displayName || "",
                title: user.title || "",
            };
            this.editOpen = true;
        },

        async sendMutation(path, payload, method = "POST") {
            const response = await fetch(path, {
                method,
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify(payload),
            });
            const body = await response.json();
            if (!response.ok || body.success !== true) {
                const message = body?.error?.message || "The operation failed";
                const unknown = body?.outcome_unknown === true;
                const error = new Error(message + (unknown ? " Remote outcome unknown; inspect remote state before retrying." : ""));
                error.outcomeUnknown = unknown;
                throw error;
            }
            return body.data || {};
        },


        async createWebexUser() {
            this.operationBusy = true;
            this.operationError = "";
            this.operationUnknown = false;
            this.operationSteps = [];
            this.licenseResultText = "";
            try {
                const created = await this.sendMutation("/api/webex/users/create", {
                    full_name: this.createForm.full_name,
                    email: this.createForm.email,
                });
                this.addOperationStep(
                    "Webex organization identity",
                    created.already_exists ? "skipped (already exists)" : "success"
                );

                if (this.createForm.assign_licenses || this.createForm.provision_wxcc) {
                    if (!this.createForm.license_ids.length) {
                        throw new Error("Select at least one license before assigning licenses or provisioning WxCC.");
                    }
                    const licenseResult = await this.sendMutation("/api/webex/users/licenses", {
                        email: this.createForm.email,
                        license_ids: this.createForm.license_ids,
                    });
                    this.licenseResultText = licenseResult.partial_success ? "License assignment partially succeeded. Verify assigned products in Control Hub." : "License assignment request accepted. Verify assigned products in Control Hub.";
                    this.addOperationStep(
                        "Webex license assignment",
                        licenseResult.partial_success ? "partial (HTTP 206)" : "accepted; verify"
                    );
                    if (licenseResult.partial_success) {
                        this.operationError = "License assignment partially succeeded. Review the response and verify the user's licenses before continuing.";
                        await this.refresh();
                        return;
                    }
                }

                if (this.createForm.provision_wxcc) {
                    if (!this.createForm.site_id || !this.createForm.agent_profile_id ||
                        !this.createForm.multimedia_profile_id || !this.createForm.skill_profile_id) {
                        throw new Error("Select Site, Skill Profile, Desktop Profile, and Multimedia Profile for WxCC provisioning.");
                    }
                    this.pendingWxccProvision = {
                        email: this.createForm.email,
                        site_id: this.createForm.site_id,
                        team_ids: this.createForm.team_ids,
                        skill_profile_id: this.createForm.skill_profile_id,
                        agent_profile_id: this.createForm.agent_profile_id,
                        multimedia_profile_id: this.createForm.multimedia_profile_id,
                    };
                    let provisioned = false;
                    for (let attempt = 0; attempt < 4 && !provisioned; attempt += 1) {
                        if (attempt > 0) await new Promise((resolve) => window.setTimeout(resolve, 10000));
                        provisioned = await this.applyWxccProvision(this.pendingWxccProvision);
                    }
                    if (!provisioned) {
                        this.addOperationStep("WxCC agent provisioning", "pending");
                        this.operationError = "Webex identity and license steps completed, but WxCC synchronization is still pending. Check again after the user appears in Contact Center.";
                        await this.refresh();
                        return;
                    }
                    this.addOperationStep("WxCC agent provisioning", "success");
                    this.pendingWxccProvision = null;
                }

                await this.refresh();
                this.error = this.createForm.provision_wxcc
                    ? "Webex identity and WxCC provisioning steps completed."
                    : (this.createForm.assign_licenses
                        ? "Webex identity created; license assignment was accepted. Verify the assigned licenses in Control Hub."
                        : "Webex organization identity created.");
                this.createOpen = false;
            } catch (error) {
                this.operationUnknown = Boolean(error.outcomeUnknown);
                this.operationError = error.message || "User provisioning workflow failed";
            } finally {
                this.operationBusy = false;
            }
        },


        async saveWebexUser() {
            this.operationBusy = true;
            this.operationError = "";
            const payload = { user_id: this.editForm.user_id };
            for (const key of ["first_name", "last_name", "display_name", "title"]) {
                const value = String(this.editForm[key] || "").trim();
                if (value) payload[key] = value;
            }
            try {
                await this.sendMutation("/api/webex/users/update", payload);
                await this.refresh();
                this.editOpen = false;
            } catch (error) {
                this.operationUnknown = Boolean(error.outcomeUnknown);
                this.operationError = error.message || "Webex user update failed";
            } finally {
                this.operationBusy = false;
            }
        },


        async setWxccUserStatus(user, enabled) {
            const userId = user.wxccUserId || user.id || user.userId;
            if (!userId) return;
            const label = enabled ? "activate Contact Center for" : "deactivate Contact Center for";
            if (!window.confirm("Are you sure you want to " + label + " " + this.userEmail(user) + "?")) return;
            this.operationBusy = true;
            this.error = "";
            try {
                const detail = await this.loadJson("/api/wxcc/users/" + encodeURIComponent(userId));
                const payload = { user_id: userId, contact_center_enabled: enabled };
                if (enabled &&
                    detail.agentCapabilitiesEnabled !== true &&
                    detail.supervisorCapabilitiesEnabled !== true) {
                    payload.agent_capabilities_enabled = true;
                }
                await this.sendMutation("/api/wxcc/users/update", payload);
                await this.refresh();
            } catch (error) {
                this.operationUnknown = Boolean(error.outcomeUnknown);
                this.error = error.message || "WxCC Contact Center status update failed";
            } finally {
                this.operationBusy = false;
            }
        },

        async setWxccUserActive(user, active) {
            const userId = user.wxccUserId || user.id || user.userId;
            if (!userId) return;
            const label = active ? "activate" : "suspend";
            if (!window.confirm("Are you sure you want to " + label + " WxCC user " + this.userEmail(user) + "?")) return;
            this.operationBusy = true;
            this.operationUnknown = false;
            this.error = "";
            try {
                await this.sendMutation("/api/wxcc/users/update", { user_id: userId, active });
                await this.refresh();
            } catch (error) {
                this.operationUnknown = Boolean(error.outcomeUnknown);
                this.error = error.message || "WxCC user status update failed";
            } finally {
                this.operationBusy = false;
            }
        },

        async setUserStatus(user, active) {
            const label = active ? "activate" : "deactivate";
            if (!window.confirm("Are you sure you want to " + label + " " + this.userEmail(user) + "?")) return;
            this.operationBusy = true;
            this.error = "";
            try {
                await this.sendMutation("/api/webex/users/status", { user_id: user.id, active });
                await this.refresh();
            } catch (error) {
                this.operationUnknown = Boolean(error.outcomeUnknown);
                this.error = error.message || "Webex status update failed";
            } finally {
                this.operationBusy = false;
            }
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
