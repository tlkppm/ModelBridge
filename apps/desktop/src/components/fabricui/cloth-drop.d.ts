export class ClothDrop {
    static G: number;
    static V0: number;
    static CATCH: {
        w: number;
        z: number;
    };
    static BOUNCE: number;
    static IMPACT_FOLD: number;
    static IMPACT_SWAY: number;
    static RIPPLE: number;
    static CLOSE: {
        ms: number;
        ease: (t: any) => number;
    };
    static GX: number;
    static GY: number;
    static FOCAL: number;
    static LAMBDA: number;
    static AMAX: number;
    static BILLOW: number;
    static SWAY: number;
    static A_SPRING: {
        w: number;
        z: number;
    };
    static S_SPRING: {
        w: number;
        z: number;
    };
    static PAD: number;
    static TOP: number;
    static DITHER: number;
    static BILLOW_SWEEP: number;
    static FOLD: {
        wl: number;
        wr: number;
        wy: number;
        openTime: number;
        closeTime: number;
        peekT: number;
        windows: number[][];
        focal: number;
        puff: number;
        grid: number;
        gravity: number;
        followXY: number;
        followZ: number;
        hold: number;
        damp: number;
        airZ: number;
        thick: number;
        iters: number;
        holdIters: number;
        crease: number;
        settle: number;
        reach: number;
        liftBase: number;
        lift: number;
        liftMax: number;
    };

    static foldMesh(W: any, H: any, step?: number, fine?: number): {
        u: number[];
        v: number[];
    };

    static fontCss(): any;

    static density(w: any, h: any): number;
    constructor({ root, body, inner, stage, canvas, shadow, onHidden, inflow, tuck, mesh, shade, pad }: {
        root: any;
        body: any;
        inner: any;
        stage: any;
        canvas: any;
        shadow?: any;
        onHidden: any;
        inflow?: boolean;
        tuck?: number;
        mesh?: any;
        shade?: string;
        pad?: number;
    });
    gu: any;
    gv: any;
    craf: number;
    reduce: MediaQueryList;
    top: number;
    hc: number;
    h: number;
    v: number;
    A: number;
    vA: number;
    S: number;
    vS: number;
    phi: number;
    raf: number;
    token: number;
    frame(now: any): void;
    popFrame(now: any): void;
    voiceFrame(now: any): void;
    cushionFrame(now: any): void;
    foldFrame(now: any): void;
    gl: any;
    show(): Promise<void>;

    hide(): void;
    ripple: {
        a: number;
        t: number;
    };
    rip: number;

    pop(): Promise<void>;
    uraf: number;
    popping: boolean;
    sliding: boolean;
    rippling: boolean;
    shaking: boolean;
    voicing: boolean;
    pt: number;
    alpha: number;
    phase: string;
    last: any;

    unpop(): void;
    flat: number;
    fadeT: NodeJS.Timeout;

    slide(dist: any, dir?: string): Promise<void>;
    sdir: string;
    sd: any;
    extraB: any;
    extraR: any;

    unslide(): void;

    swapIn(dir?: number): Promise<void>;
    rdir: number;

    speak(on: any): Promise<void>;

    billow(on: any): Promise<void>;
    vTarget: number;
    loopKind: any;
    vl: number;
    onRest: any;

    cushion(on: any, x: any, y: any): Promise<void>;
    cOn: boolean;
    cushionTo(x: any, y: any): void;
    ctx: any;
    cty: any;
    impact(x: any, y: any): Promise<void>;
    ti: number;
    tix: any;
    tiy: any;
    cushioning: boolean;
    cx: any;
    cy: any;
    vcx: number;
    vcy: number;
    D: number;
    vD: number;

    shake(): Promise<void>;

    setBack(cv: any): void;

    folded(): Promise<void>;
    fopen: boolean;

    unfold(): Promise<void>;
    fpeek: any;

    fold(): Promise<void>;

    grab(x: any, y: any): Promise<boolean>;
    drag(x: any, y: any): void;
    release(): void;

    peek(on: any): void;
    folding: boolean;
    fa: any;
    fv: number[];
    fT: any;
    ftw: any;
    fsettle: any;
    fdk: number;
    fmot: number;
    fclock: any;
    frest: any;
    fsh: {
        a: number;
        p: number;
        w: number;
        R: number;
        ca: number;
        sa: number;
    }[];
    fdx: number;
    fdy: number;
    froll: number[];
    sim: {
        NX: number;
        NY: number;
        N: number;
        m: Float32Array<ArrayBuffer>;
        pin: Uint8Array<ArrayBuffer>;
        hold: Float32Array<ArrayBuffer>;
        ca: Int32Array<ArrayBuffer>;
        cb: Int32Array<ArrayBuffer>;
        cl: Float32Array<ArrayBuffer>;
        cs: Float32Array<ArrayBuffer>;
        p: Float32Array<ArrayBuffer>;
        pp: Float32Array<ArrayBuffer>;
        t: Float32Array<ArrayBuffer>;
        d: Float32Array<ArrayBuffer>;
        floor: Float32Array<ArrayBuffer>;
        gapDn: Float32Array<ArrayBuffer>;
        gapUp: Float32Array<ArrayBuffer>;
        next: Int32Array<ArrayBuffer>;
        head: any;
        held: number;
        hand: number[];
        grab0: number[];
        loose: number;
        shead: any;
        col: {
            idx: Int32Array<ArrayBuffer>;
            wt: Float32Array<ArrayBuffer>;
            lw: Float32Array<ArrayBuffer>;
        };
        row: {
            idx: Int32Array<ArrayBuffer>;
            wt: Float32Array<ArrayBuffer>;
            lw: Float32Array<ArrayBuffer>;
        };
    };

    cut(): void;

    snap(open: any): void;

    destroy(): void;
    onHidden: any;

    prerender(): void;
    preT: NodeJS.Timeout;
    W: any;
    he: any;
    texUV: number[];
    texKey: any;
    texJob: {
        key: string;
        p: Promise<void>;
    };
    foldShade: number;
    CW: number;
    CH: number;
    dpr: number;
    snapX: any;
    snapY: number;
    landT: number;
    prog: any;
    loc: {
        aP: any;
        aN: any;
        aUV: any;
        uCanvas: any;
        uPad: any;
        uUV: any;
        uCell: any;
        uTex: any;
        uAlpha: any;
        uLX: any;
        uBack: any;
        uBackOn: any;
        uSmooth: any;
        uFold: any;
    };
    count: number;
    idxBuf: any;
    uvBuf: any;
    bP: Float32Array<ArrayBuffer>;
    bN: Float32Array<ArrayBuffer>;
    b3: Float32Array<ArrayBuffer>;
    pBuf: any;
    nBuf: any;
    tex: any;
    backTex0: any;
    fbox: number[];
    #private;
}
