type Base = { base(): void };
export type Port = Base & ({ a(): void; "b-c": number; 1: string; [k: string]: unknown } | { d: string });
type Paren = ({ p(): void });
type Ref = Base;
type Nested = { inner: { deep(): void } };
interface Shape {
  area(): number;
  readonly sides: number;
  [index: number]: string;
  (call: number): void;
  new (x: number): Shape;
  ["computed"]: string;
  "quoted-key"?: boolean;
}
abstract class Figure implements Shape {
  static count = 0;
  #secret = 1;
  private hidden = 2;
  accessor auto = 3;
  abstract area(): number;
  abstract name: string;
  constructor(public readonly sides: number) {}
  get size(): number { return this.sides; }
  set size(value: number) {}
  static { Figure.count = 1; }
  ["dyn"]() {}
  "str"() {}
  42() {}
  method() {
    class Inner { innerMethod() {} }
    const expr = class Named { notMember() {} };
    return [Inner, expr];
  }
  [k: string]: unknown;
}
export default class { anonymous() {} }
namespace Space {
  export interface InSpace { spaced(): void }
  export type AlsoIn = { also: 1 };
}
function local() {
  interface Local { localMember: 1 }
  type LocalAlias = { aliased(): void };
}
