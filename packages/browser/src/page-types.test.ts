import { describe, expectTypeOf, it } from "vitest";

import type {
  Atlas as PageAtlas,
  CampaignView as PageCampaignView,
  ViolationKind as PageViolationKind,
} from "./app/components/lib/model.js";
import type { Atlas } from "./model/atlas.js";
import type { CampaignView } from "./model/campaigns.js";

// The page's plain types against the models this package builds: the page
// names neither, and both engines write what it reads. The typecheck is the
// test. It goes with the models (#279).

type Judged<A extends { readonly violations: ReadonlyArray<unknown> }> = A["violations"][number];

describe("the page's types", () => {
  it("are the atlas, whose violations may also be of the family only the Rust engine has", () => {
    expectTypeOf<Omit<PageAtlas, "violations">>().toEqualTypeOf<Omit<Atlas, "violations">>();
    expectTypeOf<Omit<Judged<PageAtlas>, "kind">>().toEqualTypeOf<Omit<Judged<Atlas>, "kind">>();
    expectTypeOf<Exclude<PageViolationKind, "cargo">>().toEqualTypeOf<Judged<Atlas>["kind"]>();
  });

  it("are the campaign view", () => {
    expectTypeOf<PageCampaignView>().toEqualTypeOf<CampaignView>();
  });
});
