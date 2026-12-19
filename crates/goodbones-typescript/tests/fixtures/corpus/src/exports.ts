export const a = 1, { b, c: [d, ...e], ...rest } = obj, [f = 1, , g] = arr;
export let h: number;
export var i;
export function fn(): void;
export function fn(x?: number): void {}
export declare function declared(): void;
export async function* gen() {}
export class Klass {}
export abstract class Abstract {}
export interface Iface {}
export type Alias = string;
export enum Color { Red }
export const enum Const { A }
export declare const ambient: number;
export namespace Ns.Inner { export const deep = 1; }
export declare namespace Decl {}
export module Mod {}
export declare module "external-module" {}
declare global { interface Window { w: 1 } }
declare module "augmented" {}
const localConst = 1;
function localFn() {}
class LocalClass {}
interface LocalIface {}
type LocalType = 1;
enum LocalEnum {}
export { localConst, localFn as renamedFn, LocalClass, LocalIface, LocalType, LocalEnum, unknownName, localConst as default };
export { localConst as "string name" };
export {};
export type { LocalType as TypeOnly };
