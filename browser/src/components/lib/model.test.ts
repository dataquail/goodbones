import ts from "typescript";
import { describe, expect, it } from "vitest";

// `model.ts` is written by hand, and the engine writes what it describes. This
// reads the types with the compiler and holds what the engine's corpora record
// to them: a field gone, one that is new, and one whose type changed are each
// named by path. `typescript` is the root's, as `tsc` is.

const pathOf = (relative: string): string =>
  decodeURIComponent(new URL(relative, import.meta.url).pathname);

const MODEL = pathOf("./model.ts");

const CRATES = "../../../../crates";

type Json =
  null | boolean | number | string | ReadonlyArray<Json> | { readonly [key: string]: Json };

const parsed = (text: string): Json => JSON.parse(text) as Json;

const recorded = (file: string): Json => {
  const text = ts.sys.readFile(pathOf(`${CRATES}/${file}`));

  if (text === undefined) throw new Error(`${file} is not there`);

  return parsed(text);
};

const isList = (value: Json | undefined): value is ReadonlyArray<Json> => Array.isArray(value);

const at = (value: Json | undefined, key: string): Json | undefined =>
  value === undefined || value === null || typeof value !== "object" || isList(value)
    ? undefined
    : value[key];

const listed = (value: Json | undefined): ReadonlyArray<Json> => (isList(value) ? value : []);

const program = ts.createProgram([MODEL], {
  strict: true,
  exactOptionalPropertyTypes: true,
  noEmit: true,
  skipLibCheck: true,
  target: ts.ScriptTarget.ES2022,
  types: [],
});

const checker = program.getTypeChecker();

const typeNamed = (name: string): ts.Type => {
  const source = program.getSourceFile(MODEL);
  const module = source === undefined ? undefined : checker.getSymbolAtLocation(source);

  const found =
    module === undefined
      ? undefined
      : checker.getExportsOfModule(module).find((one) => one.name === name);

  if (found === undefined) throw new Error(`model.ts exports no ${name}`);

  return checker.getDeclaredTypeOfSymbol(found);
};

const isOptional = (field: ts.Symbol): boolean => (field.flags & ts.SymbolFlags.Optional) !== 0;

// Where `value` is not a `type`, each by its path; `seen` takes the path of
// each field that was held to its type, with list items and record keys as `*`.
const faultsOf = (
  value: Json,
  type: ts.Type,
  path: string,
  seen: Set<string>,
): ReadonlyArray<string> => {
  const wrong = [
    `${path}: ${JSON.stringify(value).slice(0, 60)} is no ${checker.typeToString(type)}`,
  ];

  if (type.isUnion()) {
    const tries = type.types.map((one) => {
      const met = new Set<string>();
      const faults = faultsOf(value, one, path, met);

      return { faults, met };
    });

    // The member it is, else the one it has most fields of.
    const best =
      tries.find((one) => one.faults.length === 0) ??
      tries.find(
        (one) => one.met.size > 0 && tries.every((other) => other.met.size <= one.met.size),
      );

    if (best === undefined) return wrong;
    best.met.forEach((one) => seen.add(one));

    return best.faults;
  }

  if (type.isStringLiteral() || type.isNumberLiteral()) return value === type.value ? [] : wrong;

  const name = checker.typeToString(type);

  if (value === null || typeof value !== "object") {
    const is = value === null ? "null" : typeof value;

    return is === name || String(value) === name ? [] : wrong;
  }

  if (isList(value)) {
    if (!checker.isArrayType(type)) return wrong;
    const [item] = checker.getTypeArguments(type as ts.TypeReference);

    return item === undefined
      ? wrong
      : value.flatMap((one) => faultsOf(one, item, `${path}.*`, seen));
  }

  if ((type.flags & ts.TypeFlags.Object) === 0 || checker.isArrayType(type)) return wrong;
  const record = type.getStringIndexType();

  if (record !== undefined) {
    return Object.values(value).flatMap((one) => faultsOf(one, record, `${path}.*`, seen));
  }

  const fields = checker.getPropertiesOfType(type);
  const isNew = Object.keys(value).filter((key) => fields.every((field) => field.name !== key));

  return [
    ...isNew.map((key) => `${path}.${key}: is not in model.ts`),
    ...fields.flatMap((field) => {
      const here = `${path}.${field.name}`;
      const held = value[field.name];

      if (held === undefined) return isOptional(field) ? [] : [`${here}: is missing`];
      seen.add(here);

      return faultsOf(held, checker.getTypeOfSymbol(field), here, seen);
    }),
  ];
};

// Every field a type declares, by the paths `faultsOf` gives.
const fieldsOf = (type: ts.Type, path: string): ReadonlyArray<string> => {
  if (type.isUnion()) return type.types.flatMap((one) => fieldsOf(one, path));

  if ((type.flags & ts.TypeFlags.Object) === 0) return [];

  if (checker.isArrayType(type)) {
    return checker
      .getTypeArguments(type as ts.TypeReference)
      .flatMap((one) => fieldsOf(one, `${path}.*`));
  }

  const record = type.getStringIndexType();

  if (record !== undefined) return fieldsOf(record, `${path}.*`);

  return checker.getPropertiesOfType(type).flatMap((field) => {
    const here = `${path}.${field.name}`;

    return [here, ...fieldsOf(checker.getTypeOfSymbol(field), here)];
  });
};

const held = (values: ReadonlyArray<Json>, name: string) => {
  const type = typeNamed(name);
  const seen = new Set<string>();
  const faults = values.flatMap((one) => faultsOf(one, type, name, seen));

  return {
    faults: [...new Set(faults)],
    unmet: [...new Set(fieldsOf(type, name))].filter((one) => !seen.has(one)),
  };
};

// What `browse build` writes, over the corpus's repositories.
const documents = (name: string): ReadonlyArray<Json> =>
  listed(recorded("goodbones-cli/tests/fixtures/browse.json"))
    .map((one) => at(at(one, "documents"), name))
    .filter((one) => one !== undefined && one !== null);

// An export carries no nudge. The served page's is the one `campaigns status
// --changed --json` prints.
const nudges = (): ReadonlyArray<Json> =>
  ["nudge.json", "strangler/faults.json"]
    .flatMap((file) => listed(recorded(`goodbones-campaigns/tests/fixtures/${file}`)))
    .flatMap((one) => listed(at(one, "steps")))
    .flatMap((step) => {
      const said = at(step, "stdout");

      return typeof said === "string" && said.startsWith("{") && said.includes('"testsChecked"')
        ? [parsed(said)]
        : [];
    });

describe("the page's types", { concurrent: false }, () => {
  it("are what the engine is recorded to write", () => {
    expect(held(documents("status"), "Status")).toEqual({ faults: [], unmet: [] });
    expect(held(documents("atlas"), "Atlas")).toEqual({ faults: [], unmet: [] });
    // No nudge is recorded over a sector with a note.
    expect(held(nudges(), "Nudge")).toEqual({
      faults: [],
      unmet: ["at", "by", "text"].map((one) => `Nudge.sectors.*.notes.*.${one}`),
    });
    const view = held(documents("campaigns"), "CampaignView");
    expect(view.faults).toEqual([]);
    // Nor a sector two markers claim, nor an attestation with its evidence.
    expect(view.unmet.filter((one) => !one.startsWith("CampaignView.nudge."))).toEqual([
      "CampaignView.campaigns.*.sectors.*.attested.*.evidence",
      "CampaignView.campaigns.*.drift.*.file",
      "CampaignView.campaigns.*.drift.*.sectors",
    ]);
  });

  it("miss a field that is gone, one that is new and one of another type", () => {
    const status = { name: "a", generatedAt: "b", live: true };
    const faults = (value: Json) => held([value], "Status").faults;
    expect(faults(status)).toEqual([]);
    expect(faults({ name: "a", live: true })).toEqual(["Status.generatedAt: is missing"]);
    expect(faults({ ...status, more: 1 })).toEqual(["Status.more: is not in model.ts"]);
    expect(faults({ ...status, live: "yes" })).toEqual(['Status.live: "yes" is no boolean']);
    expect(held(["imports"], "ViolationKind").faults).toHaveLength(1);
  });
});
