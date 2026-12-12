export class GooSlide {
    static LEAD: {
        w: number;
        z: number;
    };
    static TRAIL: {
        w: number;
        z: number;
    };
    static SQUASH: number;

    static "__#private@#spring"(s: any, target: any, w: any, z: any, dt: any): void;

    constructor(el: HTMLElement, { axis, keepCross }?: {
        axis?: "x" | "y";
        keepCross?: boolean;
    });
    reduce: MediaQueryList;
    a: {
        x: number;
        v: number;
    };
    b: {
        x: number;
        v: number;
    };
    tick(now: any): void;
    to(target: any, instant?: boolean): void;
    cross: any;
    crossSize: any;
    ta: any;
    tb: any;
    size: any;
    squash: number;
    placed: boolean;
    raf: number;
    forward: boolean;
    last: any;
    #private;
}
