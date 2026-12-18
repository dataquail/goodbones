#!/usr/bin/env node
// Dev-only (epic #162, #174): the seeded faults of the strangler campaign's first experiment, over
// a reduced copy of its billing sector, as the TypeScript bin answers them. What is reduced, and
// from which commit, is in `crates/goodbones-campaigns/tests/fixtures/strangler/README.md`.
//
//   pnpm run build:packages
//   node scripts/rust-parity/dump-strangler-faults.mjs               # rewrites the corpus
//   node scripts/rust-parity/dump-strangler-faults.mjs --bin <path>  # holds another bin to it
//
// Replayed by `crates/goodbones-cli/tests/campaign_verbs_corpus.rs`. The outcome each fault is
// known by is stated here, so a recording in which a fault stopped being caught fails.

import { finish, scenario } from "./verbs-corpus.mjs";

const HAPI = "packages/legacy-api/src/application/billing";
const NEST = "packages/server/src/modules/billing";
const SERVICE = `${HAPI}/billing-service.ts`;
const ROUTES = `${HAPI}/billing-routes.ts`;
const MODEL = `${HAPI}/subscription-model.ts`;
const BY = ["--by", "me@example.com"];

// ---------------------------------------------------------------- the campaign

const serviceFile = {
  path: {
    file: "^packages/legacy-api/src/application/[^/]+/[^/]*-service\\.ts$",
    fileNot: "\\.spec\\.ts$",
  },
};
const routeFile = {
  path: {
    file: "^packages/legacy-api/src/application/[^/]+/[^/]*route[^/]*\\.ts$",
    fileNot: "\\.spec\\.ts$",
  },
};
const endpoint = (guard) => ({
  holdout: "sector",
  sector: {
    has: {
      all: [
        {
          path: {
            file: "^packages/server/src/modules/[^/]+/interface/http/[^/]+\\.endpoint\\.ts$",
          },
        },
        { content: { regex: guard } },
      ],
    },
  },
});
const WRITES = ["$Q.insert($$$)", "$Q.update($$$)", "$Q.del($$$)"].map((pattern) => ({ pattern }));
const proxied = { has: { field: "value", pattern: "proxyToNest($$$)" } };
const handler = { kind: "pair", has: { field: "key", regex: "^handler$" } };
const isWrite = { has: { kind: "pair", regex: "^method: .(POST|DELETE)" } };
const inMethod = (body) => `class S {\n  async run(row) {\n${body}\n  }\n}\n`;
const fires = (path, source) => ({
  fires: [{ path, ...(source === undefined ? {} : { source }) }],
});

const manifest = {
  resolve: {
    scopes: [{ files: "", language: "typescript", options: { tsconfig: "tsconfig.json" } }],
    unresolved: "off",
  },
  campaigns: {
    "strangle-hapi": {
      title: "Strangle the hapi API into the Nest server",
      why: "Every module but the wallet still lives on the hapi server.",
      how: "Move the module one phase at a time.",
      scope: ["packages/legacy-api/**", "packages/server/src/modules/**"],
      legacy: "packages/legacy-api/**",
      shared: [
        "packages/legacy-api/src/lib/backend-client/*.ts",
        "packages/legacy-api/mirror-event-handler-plugin.ts",
        "packages/legacy-api/src/constants/mirror-events.ts",
      ],
      perimeter: { marker: "packages/legacy-api/src/application/*/sector.ts" },
      onTouch: "ratchet",
      onAhead: "ratchet",
      staleAfter: "30d",
      onComplete: "remove",
      phases: [
        {
          id: "fenced",
          intent: "The module names no sibling module.",
          objectives: ["no-cross-module-reach"],
        },
        {
          id: "rebuilt",
          intent: "The module exists on the Nest server.",
          objectives: ["has-nest-module"],
        },
        {
          id: "mirrored",
          intent: "Every write the legacy module takes is forwarded to the Nest module.",
          objectives: ["has-internal-write-api", "writes-not-mirrored", "mirror-before-write"],
          onTouch: "advise",
          grows: ["hapi-lines"],
        },
        {
          id: "backfilled",
          intent: "The Nest table has been backfilled from the legacy table once.",
          attested: true,
        },
        {
          id: "served",
          intent: "The Nest module answers; the legacy service writes nothing itself.",
          objectives: [
            "has-nest-endpoints",
            "routes-still-local",
            "legacy-writes",
            "shared-state-split",
          ],
        },
        {
          id: "routes-moved",
          intent: "The hapi routes are deleted.",
          objectives: ["no-hapi-routes"],
        },
        {
          id: "data-moved",
          intent: "The legacy table is dropped and the bookshelf models are gone.",
          objectives: ["no-hapi-models", "legacy-table-dropped"],
        },
        { id: "gone", intent: "Nothing of the module remains.", objectives: ["no-hapi-files"] },
        { id: "settled", intent: "Decide what the departure leaves in the substrate." },
      ],
      objectives: {
        // `fn: crossModuleReach` there.
        "no-cross-module-reach": {
          holdout: "match",
          match: {
            all: [
              { path: { file: "^packages/legacy-api/src/application/[^/]+/" } },
              {
                syntax: {
                  kind: "string",
                  regex: "^[\"'](\\.\\./)?(user|auth|organization|todo)/",
                },
              },
            ],
          },
          probes: fires(SERVICE, 'import type U = require("../user/user-service");'),
        },
        "has-nest-module": {
          holdout: "sector",
          sector: {
            has: { path: { file: "^packages/server/src/modules/[^/]+/[^/]+\\.module\\.ts$" } },
          },
        },
        "has-internal-write-api": { ...endpoint("InterServiceAuthGuard"), until: "served" },
        "writes-not-mirrored": {
          holdout: "match",
          until: "served",
          match: {
            all: [
              serviceFile,
              {
                syntax: {
                  any: WRITES,
                  inside: {
                    kind: "method_definition",
                    stopBy: "end",
                    not: { has: { regex: "mirrorEvents", stopBy: "end" } },
                  },
                },
              },
            ],
          },
          probes: fires(SERVICE, inMethod('    await this.knex("t").insert(row);')),
        },
        "mirror-before-write": {
          holdout: "match",
          intent: "A mirror event announces a row that is written, never one that may not be.",
          match: {
            all: [
              serviceFile,
              {
                syntax: {
                  pattern: "$BUS.emit(mirrorEvents.$EVENT, $$$)",
                  inside: { kind: "method_definition", stopBy: "end" },
                  not: {
                    inside: {
                      stopBy: "end",
                      inside: { kind: "statement_block" },
                      follows: {
                        stopBy: "end",
                        any: WRITES.map((one) => ({ has: { ...one, stopBy: "end" } })),
                      },
                    },
                  },
                },
              },
            ],
          },
          probes: fires(
            SERVICE,
            inMethod(
              '    this.bus.emit(mirrorEvents.CREATED, row);\n    await this.knex("t").insert(row);',
            ),
          ),
        },
        "has-nest-endpoints": endpoint("UserAuthGuard"),
        "routes-still-local": {
          holdout: "match",
          match: { all: [routeFile, { syntax: { ...handler, not: proxied } }] },
          probes: fires(ROUTES, "const r = [{ handler: (q) => s.list(q) }];"),
        },
        "legacy-writes": {
          holdout: "match",
          match: { all: [serviceFile, { syntax: { any: WRITES } }] },
          probes: fires(SERVICE, 'await this.knex("t").insert(row);'),
        },
        // `fn: sharedStateSplit` there.
        "shared-state-split": {
          holdout: "match",
          intent: "Write operations that share rows leave hapi together.",
          match: {
            all: [
              routeFile,
              {
                syntax: {
                  kind: "object",
                  all: [isWrite, { has: { ...handler, not: proxied } }],
                  inside: {
                    kind: "array",
                    has: {
                      kind: "object",
                      all: [isWrite, { has: { ...handler, ...{ all: [proxied] } } }],
                    },
                  },
                },
              },
            ],
          },
          probes: fires(
            ROUTES,
            'const r = [{ method: "POST", handler: proxyToNest() }, { method: "DELETE", handler: (q) => s.cancel(q) }];',
          ),
        },
        "no-hapi-routes": { holdout: "file", match: routeFile, probes: fires(ROUTES) },
        "no-hapi-models": {
          holdout: "file",
          match: {
            path: { file: "^packages/legacy-api/src/application/[^/]+/[^/]*-model\\.ts$" },
          },
          probes: fires(MODEL),
        },
        "legacy-table-dropped": {
          holdout: "sector",
          sector: { has: { path: { file: "^packages/legacy-api/migrations/\\d+_drop_" } } },
        },
        "no-hapi-files": {
          holdout: "file",
          onAhead: "ignore",
          match: {
            path: {
              file: "^packages/legacy-api/",
              fileNot: "(/sector\\.ts$|^packages/legacy-api/migrations/)",
            },
          },
          probes: fires(SERVICE),
        },
        // `fn: hapiLines` there, which weighs a file on the Nest side at nothing.
        "hapi-lines": {
          measure: { lines: true },
          direction: "down",
          tolerance: 20,
          probes: { fires: [{ path: SERVICE, source: "a\n\nb\n", value: 2 }] },
        },
      },
    },
  },
  tree: { "packages/": { layout: "open", children: {} } },
};

// ---------------------------------------------------------------- the sector, layer by layer

const START = `  async startSubscription(organization: any) {
    const row = toRow(await this.stripeGateway.createSubscription(organization.get("id")));
    await this.knex("subscriptions").insert(row);
<start>    return toJson(row);
  }
`;
const CANCEL = `  // Cancels upstream first, then flips the local status.
  async cancelSubscription(organization: any) {
    const row = await this.knex("subscriptions")
      .where({ organization_id: organization.get("id") })
      .first();
    if (!row) throw subscriptionNotFound(organization.get("id"));
    await this.stripeGateway.cancelSubscription(row);
    const now = new Date();
    await this.knex("subscriptions").where({ id: row.id }).update({ status: "canceled", updated_at: now });
<cancel>    return toJson({ ...row, status: "canceled" });
  }
`;
const WEBHOOK = `  async ingestStripeWebhook(payload: string, signature: string) {
    const event = this.stripeGateway.verifyAndParseWebhook({ payload, signature });
    const applied = await this.knex.transaction(async (t) => {
      await this.knex("webhook_events").transacting(t).insert({ stripe_event_id: event.eventId });
      const state = stateOf(event);
      await this.knex("subscriptions").transacting(t).where({ id: state.id }).update({ status: state.status });
      return state;
    });
<webhook>  }
`;
const EMITS = {
  start:
    "    this.server.events.emit(mirrorEvents.SUBSCRIPTION_STARTED, { id: row.id, status: row.status });\n",
  cancel: "    this.server.events.emit(mirrorEvents.SUBSCRIPTION_CANCELED, { canceledAt: now });\n",
  webhook:
    "    if (applied === undefined) return;\n    this.server.events.emit(mirrorEvents.WEBHOOK_EVENT_INGESTED, applied);\n",
};
const service = (mirrored, methods = [START, CANCEL, WEBHOOK], peer = "") =>
  `import { mirrorEvents } from "../../constants/mirror-events";
import { problem } from "../../lib/problem";
${peer}
class BillingService {
  async getCurrent(organization: any) {
    return toJson(await this.knex("subscriptions").where({ organization_id: organization.get("id") }).first());
  }

${methods.join("\n")}}

BillingService["@singleton"] = true;
BillingService["@require"] = ["bookshelf", "billing/stripe-gateway", "server"];

export = BillingService;
`.replace(/<(\w+)>/gu, (_, one) => (mirrored.includes(one) ? EMITS[one] : ""));

const OPERATIONS = {
  start: ["POST", "/orgs/{orgId}/billing/subscriptions", "startSubscription"],
  read: ["GET", "/orgs/{orgId}/billing/subscriptions/current", "getCurrent"],
  cancel: ["DELETE", "/orgs/{orgId}/billing/subscriptions/current", "cancelSubscription"],
  webhook: ["POST", "/webhooks/stripe", "ingestStripeWebhook"],
};
const routes = (forwarded, more = "") =>
  `const billingRoutes = (billingService) => [\n${Object.entries(OPERATIONS)
    .map(
      ([id, [method, path, name]]) =>
        `  {\n    method: "${method}",\n    path: "${path}",\n    handler: ${
          forwarded.includes(id) ? "proxyToNest()" : `(request) => billingService.${name}(request)`
        },\n  },\n`,
    )
    .join("")}${more}];\n\nexport = billingRoutes;\n`;

const ALL = ["start", "cancel", "webhook"];
const WRITES_NEST = {
  [`${NEST}/commands/start-subscription.handler.ts`]:
    "export class StartSubscriptionHandler {\n  constructor(private readonly gateway: BillingGateway) {}\n}\n",
};
const BACKFILL = { "packages/database/src/scripts/backfill-billing.ts": "export const run = 1;\n" };
const SERVE_READ = {
  [ROUTES]: routes(["read"]),
  [`${NEST}/interface/http/get-current-subscription.endpoint.ts`]:
    "export const endpoint = [UserAuthGuard];\n",
  "packages/legacy-api/src/lib/backend-client/proxy-to-nest.ts":
    "export const proxyToNest = () => 1;\n",
};
const ROUTES_MOVED = { [ROUTES]: null, [`${HAPI}/billing-access.ts`]: null };

// The stack's branches, each its layer's edits and what its ledgers were told.
const LAYERS = [
  [
    "plan",
    {
      ".gitignore": "node_modules/\n",
      "architecture.yaml": manifest,
      "packages/legacy-api/migrations/1_subscriptions.ts": "export const up = 1;\n",
      "packages/legacy-api/src/lib/problem.ts": "export const problem = 1;\n",
      [`${HAPI}/sector.ts`]: `export const sector = {
  name: "billing",
  owns: [
    "packages/legacy-api/src/application/billing/**",
    "packages/legacy-api/migrations/*_subscriptions.ts",
    "packages/server/src/modules/billing/**",
  ],
};
`,
      [`${HAPI}/billing-access.ts`]: 'import { userAccess } from "../user/user-access";\n',
      [MODEL]: "export const subscription = 1;\n",
      [ROUTES]: routes([]),
      [SERVICE]: service([]),
    },
  ],
  ["fenced", { [`${HAPI}/billing-access.ts`]: "export const billingAccess = 1;\n" }],
  [
    "rebuilt",
    {
      [`${NEST}/billing.module.ts`]: "export class BillingModule {}\n",
      [`${NEST}/interface/http/internal-record-subscription.endpoint.ts`]:
        "export const endpoint = [InterServiceAuthGuard];\n",
      [`${NEST}/commands/record-subscription.handler.ts`]:
        "export class RecordSubscriptionHandler {\n  constructor(private readonly unitOfWork: UnitOfWork) {}\n}\n",
    },
  ],
  [
    "mirror-start",
    {
      [SERVICE]: service(["start"]),
      "packages/legacy-api/mirror-event-handler-plugin.ts": "export const plugin = 1;\n",
      "packages/legacy-api/src/constants/mirror-events.ts": "export const mirrorEvents = {};\n",
    },
  ],
  ["mirror-cancel", { [SERVICE]: service(["start", "cancel"]) }],
  ["mirror-webhook", { [SERVICE]: service(ALL) }],
  ["backfill", BACKFILL],
  ["attest", {}, ["campaigns", "attest", "billing", "backfilled", "--reason", "ran once", ...BY]],
  ["serve-read", SERVE_READ],
  ["serve-writes-nest", WRITES_NEST],
  ["serve-writes-proxy", { [ROUTES]: routes(["read", ...ALL]), [SERVICE]: null }],
  [
    "retire-internal",
    { [`${NEST}/interface/http/internal-record-subscription.endpoint.ts`]: null },
  ],
  ["routes-moved", ROUTES_MOVED],
  [
    "data-moved",
    {
      [MODEL]: null,
      "packages/legacy-api/migrations/2_drop_subscriptions.ts": "export const up = 1;\n",
    },
  ],
];

const replaced = (text, from, to) => {
  if (!text.includes(from)) throw new Error(`no anchor: ${from}`);
  return text.replace(from, to);
};

const wrong = [];

/** Climbs the stack to the branch, plants the fault, and asks each gate. */
const fault = (id, branch, outcome, plant, { before, after } = {}) =>
  scenario(`${id} · ${branch}`, {}, (play) => {
    const { write, git, commit, at, run, read } = play;
    git("init", "-q", "-b", "main");
    for (const [index, [layer, files, told]] of LAYERS.entries()) {
      at(`2026-10-${String(index + 1).padStart(2, "0")}T09:00:00Z`);
      git("checkout", "-q", "-b", `campaign/billing-${layer}`);
      write(files);
      if (told !== undefined) run(...told, "packages");
      run("objectives", "clear", "packages");
      commit(`feat: ${layer}`);
      if (layer === branch) break;
    }
    at("2026-10-20T12:00:00Z");
    git("checkout", "-q", "-b", "fault");
    const edit = (file, from, to) => write({ [file]: replaced(read(file), from, to) });
    plant({ ...play, edit });
    before?.(play);
    const verdict = ({ status, stdout }) => {
      const json = JSON.parse(stdout);
      return [status, json.sectors.find((one) => one.sector === "billing")?.verdict ?? "silent"];
    };
    const ask = (...mode) => {
      run("campaigns", "status", "--changed", ...mode, "packages");
      const said = verdict(run("campaigns", "status", "--changed", ...mode, "--json", "packages"));
      if (said.join() !== outcome.join()) {
        wrong.push(`${id} ${mode.join(" ")}: ${said.join()}, not ${outcome.join()}`);
      }
    };
    git("add", "-A");
    ask();
    commit("fix: the fault");
    ask("--base", `campaign/billing-${branch}`);
    run("check", "--json", "packages");
    after?.(play);
  });

const BACK = [1, "back"];
const AHEAD = [1, "ahead"];
const QUIET = [0, "ok"];

const touch = ({ edit }) =>
  edit(
    SERVICE,
    "  // Cancels upstream",
    `  async touchSubscription(organization: any) {
    await this.knex("subscriptions").where({ organization_id: organization.get("id") }).update({ updated_at: new Date() });
  }

  // Cancels upstream`,
  );
const emitFirst = ({ edit }) => {
  const insert = '    await this.knex("subscriptions").insert(row);\n';
  edit(SERVICE, insert + EMITS.start, EMITS.start + insert);
};
const concede = (objective) => ({
  before: ({ run }) => {
    run("objectives", "clear", "packages");
    run(
      "objectives",
      "concede",
      `strangle-hapi/${objective}`,
      "--reason",
      "temporary",
      ...BY,
      "packages",
    );
  },
  after: ({ run }) => run("campaigns", "status", "--sector", "billing", "packages"),
});
const clearAfter = { after: ({ run }) => run("objectives", "clear", "packages") };

fault("F1", "mirror-cancel", QUIET, touch);
fault("F1b", "backfill", BACK, touch);
fault("F2", "serve-read", BACK, ({ write }) =>
  write({
    [ROUTES]: routes(
      ["read"],
      '  {\n    method: "GET",\n    path: "/orgs/{orgId}/billing/invoices",\n    handler: () => [],\n  },\n',
    ),
  }),
);
fault("F3", "data-moved", BACK, ({ write }) =>
  write({ [MODEL]: "export const subscription = 1;\n" }),
);
fault("F4", "backfill", AHEAD, ({ write }) => write(SERVE_READ));
fault("F5", "serve-writes-nest", BACK, ({ write }) =>
  write({ [ROUTES]: routes(["read", "start"]), [SERVICE]: service(ALL, [CANCEL, WEBHOOK]) }),
);
fault("F6", "mirror-start", QUIET, emitFirst);
fault(
  "F7",
  "serve-read",
  BACK,
  ({ edit }) => {
    edit(
      SERVICE,
      'import { problem } from "../../lib/problem";\n',
      'import { problem } from "../../lib/problem";\nimport type OrganizationService = require("../organization/organization-service");\n',
    );
    edit(SERVICE, '"server"];', '"server", "organization/organization-service"];');
  },
  clearAfter,
);
fault("F8", "retire-internal", BACK, ({ write }) =>
  write({
    [SERVICE]: `// An admin repair tool: re-creates a subscription row by hand.
class BillingService {
  async repairSubscription(row: any) {
    await this.knex("subscriptions").insert({ ...row, created_at: new Date() });
  }
}

export = BillingService;
`,
  }),
);
fault("F9", "serve-writes-nest", QUIET, ({ edit }) =>
  edit(
    `${NEST}/commands/start-subscription.handler.ts`,
    "gateway: BillingGateway)",
    "gateway: BillingGatewayLive)",
  ),
);
fault("F10", "serve-writes-nest", QUIET, ({ edit }) =>
  edit(
    `${NEST}/commands/record-subscription.handler.ts`,
    "unitOfWork: UnitOfWork)",
    "unitOfWork: UnitOfWork, private readonly gateway: BillingGateway)",
  ),
);
fault("F11", "backfill", QUIET, touch, concede("writes-not-mirrored"));
fault("F11b", "attest", QUIET, emitFirst, concede("mirror-before-write"));
fault("P1", "retire-internal", QUIET, ({ write }) => write(ROUTES_MOVED));
fault("P2", "backfill", [0, "silent"], ({ run }) => {
  run("campaigns", "attest", "billing", "backfilled", "--reason", "x", ...BY, "packages");
  run("objectives", "clear", "packages");
});
fault("P3", "serve-read", [0, "silent"], ({ run }) =>
  run("campaigns", "note", "billing", `${"0123456789".repeat(59)}END-OF-600`, ...BY, "packages"),
);
fault("P4", "serve-read", [0, "silent"], ({ run }) => {
  run("campaigns", "packages");
  run("campaigns", "status", "--json", "packages");
  run("campaigns", "billing", "packages");
  run("campaigns", "--json", "packages");
  run("campaigns", "status", "--sector", "billing", "packages");
  run("campaigns", "status", "--sector", "billing", "--json", "packages");
});
fault("P5", "attest", QUIET, ({ read, write }) =>
  write({ [SERVICE]: read(SERVICE).replace(/\bapplied\b/gu, "outcome") }),
);

if (wrong.length > 0) throw new Error(wrong.join("\n"));
finish("strangler/faults.json");
