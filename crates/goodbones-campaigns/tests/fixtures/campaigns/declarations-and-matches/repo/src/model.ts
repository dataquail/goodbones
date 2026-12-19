class Base {}
export class Order extends Base { handleCreate() {} }
export class Invoice { handlePay() { eval('x'); } total() {} }
export interface Shape { handleShape(): void }
