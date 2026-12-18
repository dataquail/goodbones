import { b as bee, type C } from "./b.js";
import * as ns from "node:fs";
export function outer(x: string) {
  const s = "👋"; bee(s);
  return [1].map((one) => inner(one));
}
export interface Port { run(): void }
export default class {}
