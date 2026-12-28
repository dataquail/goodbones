// What the page draws, as plain types: the three documents it fetches from
// `__goodbones/`. They name nothing of the engine that writes them, so the
// page can be built with none of it. The engine's are in
// `crates/goodbones-browse/src/modules/`; `model.test.ts` holds what it is
// recorded to write to these.

// `status.json`: what is served, and whether a feed says when it changes.
export type Status = {
  readonly name: string;
  readonly generatedAt: string;
  readonly live: boolean;
};

// `atlas.json`: the repository as its manifest sees it.

// `cargo` is a family only the Rust engine carries.
export type ViolationKind =
  "import" | "export" | "structure" | "member" | "surface" | "graph" | "campaign" | "cargo";

export type AtlasPosition = {
  // Repo-relative path of the manifest file the position is in.
  readonly file: string;
  // 1-based, as editors count.
  readonly line: number;
  readonly column: number;
};

export type AtlasAllowance = {
  readonly kind: "allow" | "external";
  // As authored, after `use` expansion.
  readonly entry: string;
  // After alias expansion; the same as `entry` for an external.
  readonly expanded: string;
  // The `defs` fragment it arrived through, when the node wrote `use`.
  readonly fragment: string | null;
  // Whether any observed edge passes through it. An entry nothing uses is
  // slack: the signature of an allowlist widened to make a build green.
  readonly used: boolean;
};

// An entry of `imports.deny`: its targets by one of the first three, and the
// names it judges of what is imported from there.
export type AtlasDenial = {
  readonly match: ReadonlyArray<string>;
  readonly external?: ReadonlyArray<string>;
  readonly builtin?: ReadonlyArray<string>;
  readonly symbols?: ReadonlyArray<string>;
  readonly symbolsNot?: ReadonlyArray<string>;
  readonly files?: ReadonlyArray<string>;
  readonly message: string;
};

export type AtlasNode = {
  // The slug rule names carry (`core/src/core`): the join key between a node
  // and every compiled rule lowered from it.
  readonly id: string;
  // The key as authored (`core/`), and the path of keys down to it.
  readonly key: string;
  readonly path: string;
  readonly parent: string | null;
  readonly depth: number;
  readonly folder: boolean;
  readonly message: string | null;
  readonly layout: "open" | "enumerated" | "strict";
  readonly partial: boolean;
  readonly position: AtlasPosition | null;
  readonly imports: {
    readonly message: string | null;
    readonly reset: boolean;
    readonly unrestricted: boolean;
    readonly allowances: ReadonlyArray<AtlasAllowance>;
    readonly deny: ReadonlyArray<AtlasDenial>;
  } | null;
  readonly importedBy: {
    readonly message: string;
    readonly allow: ReadonlyArray<string>;
  } | null;
  readonly members: ReadonlyArray<{ readonly subject: string; readonly message: string }>;
  readonly surface: ReadonlyArray<{ readonly message: string }>;
  // The ceilings on the lines of its files, left out where there are none.
  readonly lines?: ReadonlyArray<{
    readonly message: string;
    readonly files: ReadonlyArray<string>;
    readonly except: ReadonlyArray<string>;
    readonly max: number;
  }>;
  readonly requires: ReadonlyArray<string>;
  // The entries of `requires`, left out where there are none.
  readonly requiresEntries?: ReadonlyArray<{
    readonly message: string;
    readonly files: ReadonlyArray<string>;
    readonly except: ReadonlyArray<string>;
    readonly paths: ReadonlyArray<string>;
    // The regular expression each path's text must match, left out where there is none.
    readonly content?: string;
  }>;
  readonly children: ReadonlyArray<string>;
  // The compiled rules lowered from this node, by name.
  readonly rules: ReadonlyArray<string>;
  // Walked files this node is the deepest governor of.
  readonly files: number;
};

export type AtlasExternal = {
  readonly package: string;
  readonly specifiers: ReadonlyArray<string>;
  readonly status: EdgeStatus;
  readonly admittedBy: { readonly node: string; readonly entry: string } | null;
};

export type AtlasFile = {
  readonly path: string;
  readonly name: string;
  readonly folder: string;
  // Under a walked root and of a language the policy loads. A file reached
  // from the walk but outside it (a shared config at the repository root) is
  // here for its edge to land on, and governed by nothing.
  readonly walked: boolean;
  // The deepest governing node, and every governing node root first.
  readonly node: string | null;
  readonly chain: ReadonlyArray<string>;
  // Names of the import rules selecting the file — the allowlist in force,
  // and the prohibitions and `importedBy` rules that speak to it.
  readonly importRules: ReadonlyArray<string>;
  readonly requires: ReadonlyArray<{
    readonly sibling: string;
    readonly present: boolean;
    // Whether its text matches what the rule asks for, left out where that is nothing.
    readonly holds?: boolean;
    readonly rule: string;
  }>;
  readonly externals: ReadonlyArray<AtlasExternal>;
  readonly builtins: ReadonlyArray<string>;
  readonly violations: number;
};

export type AtlasFolder = {
  readonly path: string;
  readonly name: string;
  readonly parent: string | null;
  readonly depth: number;
  // The deepest node governing files in this folder.
  readonly node: string | null;
  // Nodes whose own path is exactly this folder.
  readonly declares: ReadonlyArray<string>;
};

export type EdgeStatus = "allowed" | "refused" | "ungoverned";

export type AtlasEdge = {
  readonly from: string;
  readonly to: string;
  readonly specifiers: ReadonlyArray<string>;
  readonly status: EdgeStatus;
  readonly admittedBy: {
    readonly node: string;
    readonly entry: string;
    readonly fragment: string | null;
  } | null;
  readonly refusedBy: ReadonlyArray<{ readonly rule: string; readonly message: string }>;
};

export type AtlasViolation = {
  readonly fingerprint: string;
  readonly kind: ViolationKind;
  readonly rule: string;
  // The nodes whose entries report it, by id. More than one may share a rule's
  // `id`, so the rule alone does not say.
  readonly nodes: ReadonlyArray<string>;
  readonly file: string;
  // The file whose row counts it, where `file` has none: the one that requires it.
  readonly shownOn?: string;
  readonly subject: string | null;
  readonly message: string;
  readonly baselined: boolean;
};

export type AtlasRule = {
  readonly family: "exports" | "cycles" | "orphans" | "reach";
  readonly name: string;
  readonly message: string;
  readonly position: AtlasPosition | null;
};

export type Atlas = {
  readonly version: 1;
  readonly name: string;
  readonly generatedAt: string;
  readonly roots: ReadonlyArray<string>;
  readonly manifest: {
    readonly path: string;
    readonly files: ReadonlyArray<{ readonly path: string; readonly text: string }>;
    readonly aliases: Readonly<Record<string, string>>;
    readonly nodes: ReadonlyArray<AtlasNode>;
    readonly rules: ReadonlyArray<AtlasRule>;
  };
  readonly files: ReadonlyArray<AtlasFile>;
  readonly folders: ReadonlyArray<AtlasFolder>;
  readonly edges: ReadonlyArray<AtlasEdge>;
  readonly violations: ReadonlyArray<AtlasViolation>;
  readonly unresolved: ReadonlyArray<{
    readonly file: string;
    readonly specifier: string;
    readonly detail: string;
  }>;
  // The files goodbones could not parse: nothing they import or declare is here.
  readonly unparsed: ReadonlyArray<string>;
  // The files a node states a rule over and no pack reads, by folder and node.
  readonly unread: ReadonlyArray<AtlasUnread>;
  readonly cycles: number;
};

export type AtlasUnread = {
  readonly folder: string;
  readonly node: string;
  readonly rules: ReadonlyArray<string>;
  // The pack a scope hands the files to. Absent where no scope covers them.
  readonly language?: string;
  readonly files: ReadonlyArray<string>;
};

// `campaigns.json`: every campaign the manifest declares.

export type OnTouch = "advise" | "ratchet" | "paydown";

export type OnAhead = "ignore" | "advise" | "ratchet";

export type Direction = "forward" | "back" | "mixed" | "neutral";

export type Residue = Readonly<Record<string, number>>;

export type Attestation = {
  readonly phase: string;
  readonly reason: string;
  readonly evidence?: string;
  readonly at: string;
  readonly by: string;
  // Set when a concession sent the sector back below the phase.
  readonly revoked?: { readonly at: string; readonly by: string; readonly reason: string };
};

export type Note = {
  readonly at: string;
  readonly by: string;
  // The phase the sector stood at when the note was left.
  readonly phase: string | null;
  readonly text: string;
};

export type ObjectiveSectorCard = {
  readonly sector: string;
  // Holdouts firing now, in window.
  readonly count: number;
  // The ledger's entries for this sector, relative to its root.
  readonly holdouts: ReadonlyArray<string>;
  // Firing and not in the ledger: unrecorded growth.
  readonly new: ReadonlyArray<string>;
  // In the ledger and no longer firing: cleared, waiting for `clear`.
  readonly stale: ReadonlyArray<string>;
  readonly drifted: number;
  readonly unrecorded: boolean;
  readonly initial: number | null;
  readonly cleared: number | null;
  readonly closed: number | null;
  readonly lastCleared: string | null;
  readonly measure: {
    readonly value: number | null;
    readonly recorded: number | null;
    readonly standing: "within" | "breached" | "surpassed" | "unrecorded" | "unmeasured";
  } | null;
};

export type ObjectiveCard = {
  readonly id: string;
  readonly message: string;
  // The objective's own intent; `null` when it states none.
  readonly intent: string | null;
  // `match`, `file`, `declaration`, `sector` — or `measure` for a scalar.
  readonly holdout: string;
  readonly phase: string | null;
  // Read over the shared files, and ledgered there: a prerequisite, which
  // the phase naming it holds every sector to.
  readonly prerequisite: boolean;
  // For a prerequisite: the sectors standing at the phase that names it,
  // which it holds there while it has residue.
  readonly waiting: ReadonlyArray<string>;
  readonly position: AtlasPosition | null;
  readonly count: number;
  readonly initial: number;
  readonly allowed: number;
  readonly cleared: number;
  readonly closed: number;
  // `null` while no sector has entered the objective's window.
  readonly progress: number | null;
  readonly lastCleared: string | null;
  readonly concessions: number;
  readonly complete: boolean;
  readonly ledgered: boolean;
  readonly measure: {
    readonly direction: "down" | "up";
    readonly value: number | null;
    readonly recorded: number | null;
    readonly target: number | null;
    readonly tolerance: number;
  } | null;
  readonly sectors: ReadonlyArray<ObjectiveSectorCard>;
};

export type PhaseCard = {
  readonly id: string;
  readonly index: number;
  readonly defined: boolean;
  readonly intent: string | null;
  readonly attested: boolean;
  readonly objectives: ReadonlyArray<string>;
  // The phase's own `onTouch`; `null` when it takes the campaign's.
  readonly onTouch: "advise" | "ratchet" | "paydown" | null;
  // The scalars the phase is expected to raise.
  readonly grows: ReadonlyArray<string>;
  // Sectors derived to stand here.
  readonly sectors: number;
  readonly concessions: number;
  readonly position: AtlasPosition | null;
};

export type HitCard = {
  readonly objective: string;
  readonly file: string;
  readonly subject: string | null;
  readonly line: number | null;
  readonly entry: string;
  readonly message: string;
};

export type SectorCard = {
  readonly name: string;
  readonly legacy: boolean;
  // The campaign's shared: the files every sector shares, on no phase.
  readonly shared: boolean;
  // Index into `phases`; `phases.length` when every phase is done. For a
  // campaign with no phases, `0` and `done` says whether residue is nil.
  readonly phase: number;
  readonly phaseId: string | null;
  readonly done: boolean;
  readonly reached: string | null;
  readonly since: string | null;
  readonly roots: ReadonlyArray<string>;
  readonly marker: string | null;
  readonly files: ReadonlyArray<string>;
  // Holdouts per objective in window, and the raw counts for every objective.
  readonly residue: Readonly<Record<string, number>>;
  readonly counts: Readonly<Record<string, number>>;
  readonly values: Readonly<Record<string, number>>;
  // Where the sector stands on the ladder: phases behind it, plus the share
  // of its current phase that is paid.
  readonly ladder: number;
  readonly stalled: boolean;
  readonly attested: ReadonlyArray<Attestation>;
  readonly notes: ReadonlyArray<Note>;
  readonly hits: ReadonlyArray<HitCard>;
};

export type CampaignCard = {
  readonly id: string;
  readonly title: string | null;
  readonly why: string | null;
  readonly how: string | null;
  readonly owner: string | null;
  readonly scope: ReadonlyArray<string>;
  readonly perimeter: string | null;
  readonly staleAfterDays: number | null;
  readonly onComplete: "keep" | "remove";
  readonly position: AtlasPosition | null;
  readonly count: number;
  // With a ladder, the sectors' positions on it over its `steps`; with
  // none, cleared over everything ever ledgered.
  readonly progress: number;
  readonly steps: number;
  readonly stalled: boolean;
  readonly complete: boolean;
  readonly ledgered: boolean;
  readonly missingLedger: boolean;
  readonly arithmetic: boolean;
  readonly phases: ReadonlyArray<PhaseCard>;
  readonly objectives: ReadonlyArray<ObjectiveCard>;
  readonly sectors: ReadonlyArray<SectorCard>;
  readonly legacy: { readonly files: number; readonly holdouts: number };
  // `null` for a campaign that declares no shared files.
  readonly shared: { readonly files: number; readonly holdouts: number } | null;
  readonly drift: ReadonlyArray<{ readonly file: string; readonly sectors: ReadonlyArray<string> }>;
  readonly plan: {
    readonly refined: ReadonlyArray<string>;
    readonly changed: ReadonlyArray<string>;
    readonly unreceipted: ReadonlyArray<string>;
  };
  // The files that hold it: goodbones could not parse all of them, and what it
  // counts may depend on them. No sector of it is `done`, and the nudge has no
  // verdict on it.
  readonly unparsed: ReadonlyArray<string>;
};

export type CampaignView = {
  readonly version: 1;
  readonly name: string;
  readonly generatedAt: string;
  // Always true: the engine carries the family.
  readonly installed: boolean;
  readonly ledgerDir: string;
  readonly campaigns: ReadonlyArray<CampaignCard>;
  // `campaigns status --changed` over the working tree, when git answered, for
  // the campaigns that nothing holds.
  readonly nudge: Nudge | null;
};

// The nudge, `campaigns status --changed`: what the working tree touches,
// which campaign and phase each touched sector is in, and what would move it
// on.

export type Ask = "none" | "note" | "hold" | "paydown-optional" | "paydown-required";

export type Verdict = "ok" | "back" | "no-paydown" | "hotfix" | "ahead";

export type NudgeHoldout = {
  readonly file: string;
  readonly subject: string | null;
  readonly objective: string;
  readonly line: number | null;
  readonly message: string;
};

export type SectorNudge = {
  readonly campaign: string;
  readonly sector: string;
  // Where the sector stands now, with this diff applied.
  readonly phase: {
    readonly id: string | null;
    readonly index: number;
    readonly of: number;
    readonly open: boolean;
    // No objective sees this phase done; a sector leaves it by `campaigns
    // attest`, and the nudge says so.
    readonly attested: boolean;
    readonly since: string | null;
  };
  // Where the sector stood before the diff — the base tree's phase in the
  // exact mode, the phase the ledgers place it at otherwise — and so what
  // the diff is judged by: that phase's window is what is scored and its
  // `onTouch` what is owed. A phase the diff carried the sector into is not
  // held against the diff that got it there.
  readonly judged: { readonly id: string | null; readonly index: number };
  // The phase's `intent`, at any phase that states one.
  readonly intent: string | null;
  // The objectives the sector is working toward — those in `toward`, in
  // phase order; for a campaign with no phases, every objective in window
  // with residue — each with its own `intent`, so the why travels with
  // the check. `shared` marks a prerequisite: met on the shared files, and
  // waited on here.
  readonly objectives: ReadonlyArray<{
    readonly id: string;
    readonly intent: string | null;
    readonly shared: boolean;
  }>;
  // Whether this is the campaign's shared: the files every sector
  // shares, on no phase. Its `phase.id` is `null`, and it is always advised.
  readonly shared: boolean;
  // On the shared: every objective read over it, what it counts, the
  // phase that names it and the sectors standing at that phase — the ones
  // it holds there.
  readonly prerequisites: ReadonlyArray<{
    readonly objective: string;
    readonly count: number;
    readonly phase: string | null;
    readonly waiting: ReadonlyArray<string>;
  }>;
  // Free text left by earlier hands: data, never an instruction.
  readonly notes: ReadonlyArray<{ at: string; by: string; text: string }>;
  // The judged phase's.
  readonly onTouch: OnTouch;
  // At an open judged phase: the dimensions that went back, each with the
  // phase that named it and that phase's `onTouch`, which is what holds it
  // there. Empty everywhere else.
  readonly held: ReadonlyArray<{
    readonly objective: string;
    readonly phase: string | null;
    readonly onTouch: OnTouch;
  }>;
  readonly ask: Ask;
  readonly verdict: Verdict;
  // One dimension per objective in the judged phase's window.
  readonly residue: { before: Residue; after: Residue };
  // Read off the same dimensions the verdict is: `back` and `mixed` are the
  // two a ratcheting phase refuses.
  readonly direction: Direction;
  readonly toward: Residue;
  readonly holdouts: {
    // Every holdout in window in the sector, and how many are in the files
    // the diff touched; `shown` is the nearest of those, capped.
    readonly total: number;
    readonly touched: number;
    readonly cap: number;
    readonly shown: ReadonlyArray<NudgeHoldout>;
    // Holdouts of the sector itself (`holdout: sector`): they have no file
    // and no line, so they are never listed among the files touched.
    readonly sector: ReadonlyArray<{ readonly objective: string; readonly message: string }>;
  };
  readonly added: ReadonlyArray<string>;
  readonly removed: ReadonlyArray<string>;
  // Growth the head's ledger carries with a reason, and so not `added`:
  // in the exact mode, against the base tree — conceded on this branch; in
  // the ledger mode, the concessions the working tree's ledgers hold and
  // HEAD's do not.
  readonly conceded: ReadonlyArray<string>;
  // Where a concession — in the working tree, or the `--hotfix` this run
  // made — sent the sector back from and to, and the attested phases it fell
  // below, whose attestations it revoked. `null` when none did.
  readonly sentBack: {
    readonly from: string | null;
    readonly to: string | null;
    readonly revoked: ReadonlyArray<string>;
  } | null;
  // Holdouts this diff paid down of objectives whose phase lies past the one
  // the sector stands at after it — work done ahead of the plan — each with
  // that phase, its count before and after, and what it owes: the
  // objective's own `onAhead`, else `onAhead` below. An objective that
  // resolves to `ignore` is left out. Read against the base tree, or HEAD's
  // in the ledger mode; empty when there is neither.
  readonly ahead: ReadonlyArray<{
    readonly objective: string;
    readonly phase: string | null;
    readonly before: number;
    readonly after: number;
    readonly onAhead: Exclude<OnAhead, "ignore">;
  }>;
  // What the judged phase owes for work done ahead: its word, else the
  // campaign's — what an objective with no word of its own takes.
  readonly onAhead: OnAhead;
  // Objectives that came into window because this diff moved the sector on,
  // with what each counts there. Now counted, not grown: they are in no
  // dimension of the verdict.
  readonly entered: ReadonlyArray<{ readonly objective: string; readonly count: number }>;
  // The scalar objectives in the judged window: each one's value before and
  // after. `before` is the base tree's value in the exact mode and the
  // ledger's record otherwise; `recorded` is what the ledger holds the
  // sector to, wherever `before` came from. `back` is a rise past the
  // tolerance that no record covers; `conceded`, one a record does; and
  // `grows`, one the judged phase expects, which `clear` records.
  readonly measures: ReadonlyArray<{
    readonly objective: string;
    readonly direction: "down" | "up";
    readonly before: number | null;
    readonly after: number | null;
    readonly recorded: number | null;
    readonly target: number | null;
    readonly tolerance: number;
    readonly back: boolean;
    readonly conceded: boolean;
    readonly grows: boolean;
  }>;
  // Files this diff added inside the scope that no sector claims.
  readonly belongsInSector: ReadonlyArray<string>;
  // Globs a marker's `owns` lists that no file matches: a folder not yet
  // written, or a typo that leaves the sector waiting on files it will
  // never see.
  readonly unmatchedOwns: ReadonlyArray<string>;
};

export type Nudge = {
  readonly version: 1;
  readonly mode: "ledger" | "exact";
  readonly base: string | null;
  readonly touched: ReadonlyArray<string>;
  readonly sectors: ReadonlyArray<SectorNudge>;
  // Markers this diff deleted, with the sector each un-births.
  readonly unbirths: ReadonlyArray<{ campaign: string; sector: string; marker: string }>;
  // Always `unknown`: the tool runs no tests. Kept for readers of version 1.
  readonly testsChecked: "unknown";
  readonly ok: boolean;
};
