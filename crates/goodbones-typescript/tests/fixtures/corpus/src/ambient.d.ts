import type { a } from "./lib/index.js";
declare global {
  interface Window {
    a: typeof a;
  }
}
