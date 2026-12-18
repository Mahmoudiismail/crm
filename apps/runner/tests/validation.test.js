const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const source = fs.readFileSync(
    path.join(__dirname, "../src/runner/assets/js/validation.js"),
    "utf8",
);
const context = { window: {} };
vm.runInNewContext(source, context);

function serializeArgument({ value = "", argType = "date_var", dependenciesSatisfied, mappedDateArg } = {}) {
    const container = {
        dataset: {
            dependenciesSatisfied,
            mappedDateArg,
        },
    };
    const input = {
        value,
        required: false,
        checked: false,
        style: {},
        getAttribute(name) {
            return {
                "data-arg-name": "--start-date",
                "data-arg-type": argType,
            }[name] ?? null;
        },
        closest(selector) {
            return selector === ".arg-container" ? container : null;
        },
    };
    const hidden = { value: "" };
    const dynamicInputs = {
        querySelectorAll() {
            return [input];
        },
    };

    context.window.validation.serializeExternalApp(dynamicInputs, hidden);
    return JSON.parse(hidden.value);
}

test("manifest arguments are serialized only when available", async (t) => {
    await t.test("omits an argument with unsatisfied dependencies", () => {
        assert.deepEqual(
            serializeArgument({ value: "", dependenciesSatisfied: "false" }),
            {},
        );
    });

    await t.test("keeps an argument when its dependencies are satisfied", () => {
        assert.deepEqual(
            serializeArgument({ value: "2026-11-03", dependenciesSatisfied: "true" }),
            { "--start-date": "2026-11-03" },
        );
    });

    await t.test("persists an explicitly cleared optional text argument", () => {
        assert.deepEqual(
            serializeArgument({
                value: "",
                argType: "string",
                dependenciesSatisfied: "true",
            }),
            { "--start-date": "" },
        );
    });

    await t.test("omits a date argument mapped to periodization", () => {
        assert.deepEqual(
            serializeArgument({ value: "", dependenciesSatisfied: "true", mappedDateArg: "true" }),
            {},
        );
    });
});


test("Runner UI interaction is Alpine-driven", () => {
    const runnerRoot = path.join(__dirname, "../src/runner");
    const template = fs.readFileSync(
        path.join(runnerRoot, "gui/templates.rs"),
        "utf8",
    );
    const shell = fs.readFileSync(
        path.join(runnerRoot, "gui/components.rs"),
        "utf8",
    );
    const scripts = [
        "common.js",
        "api.js",
        "notifications.js",
        "validation.js",
        "forms.js",
        "crm-manager.js",
    ].map((name) =>
        fs.readFileSync(path.join(runnerRoot, "assets/js", name), "utf8"),
    );

    assert.match(template, /x-data="runnerShell\(\)"/);
    assert.match(template, /x-data="crmManager\(\)"/);
    assert.match(template, /@submit\.prevent=/);
    assert.match(template, /@click=/);
    assert.doesNotMatch(template, /\bonclick\s*=/i);
    assert.doesNotMatch(template, /\bonchange\s*=/i);
    assert.doesNotMatch(template, /\bonsubmit\s*=/i);

    for (const source of scripts) {
        assert.doesNotMatch(source, /addEventListener\s*\(/);
    }
});

test("all local Runner scripts are served and Alpine is not loaded from a CDN", () => {
    const runnerRoot = path.join(__dirname, "../src/runner");
    const template = fs.readFileSync(
        path.join(runnerRoot, "gui/components.rs"),
        "utf8",
    );
    const routes = fs.readFileSync(
        path.join(runnerRoot, "gui/routes.rs"),
        "utf8",
    );
    const scriptSources = [...template.matchAll(/src="\/assets\/js\/([^"]+\.js)/g)]
        .map((match) => match[1]);

    assert.ok(scriptSources.includes("alpine.min.js"));
    assert.ok(scriptSources.includes("crm-manager.js"));
    for (const script of scriptSources) {
        assert.match(routes, new RegExp(
            'route_path == "/assets/js/' + script.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + '"',
        ));
    }
    assert.doesNotMatch(template, /alpinejs\.dev|cdn\.jsdelivr\.net\/npm\/alpine/i);
    assert.ok(fs.statSync(path.join(runnerRoot, "assets/js/alpine.min.js")).size > 40000);
});
