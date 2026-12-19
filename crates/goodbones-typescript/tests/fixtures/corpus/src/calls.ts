declare const x: any;
declare function f(...args: unknown[]): unknown;
f();
x.f();
x?.g();
x.h?.();
(x.f)();
(x).f();
x["computed"]();
x[f]();
(0, x.seq)();
f<string>();
new Thing();
x.a.b.c();
x!.nonNull();
(x as any).cast();
tag`template ${f()}`;
`${x.inTemplate()} and ${f()}`;
class Child extends Parent {
  constructor() { super(); super.method(); this.#priv(); }
  #priv() {}
  @decorate() decorated() {}
}
@classDecorator({ option: f() })
class Decorated {}
const arrow = () => x.inArrow(f(x.arg()));
async function* gen() { await x.awaited(); yield f(); }
