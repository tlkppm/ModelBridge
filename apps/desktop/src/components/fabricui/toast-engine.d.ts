export function agent(toaster: Toaster, { title, description, state, progress }: {
    title: string;
    description?: string;
    state?: string;
    progress?: number;
}): {
    step({ title, description, state, progress, actions: acts, expire }: {
        title: any;
        description: any;
        state?: string;
        progress: any;
        actions?: any[];
        expire?: number;
    }):  any;
    dismiss(): void;
    readonly gone: boolean;
};

export class Toaster {

    constructor(list: HTMLElement, { max, duration }?: {
        max?: number;
        duration?: number;
    });
    toasts: any[];
    paused: boolean;

    show({ title, description, kind, action, duration, agent }: {
        title: string;
        description?: string;
        kind?: string;
        action?: {
            label: string;
            onClick?: () => void;
        } | null;
        duration?: number;
        agent?: boolean;
    }): {
        el: HTMLLIElement;
        duration: number;
        left: number;
        gone: boolean;
    };

    expire(t: any, ms: any): void;
    dismiss(t: any): void;

    destroy(): void;
    #private;
}

export class Weave {
    static N: number;
    static BAYER: number[];

    constructor(canvas: HTMLCanvasElement);
    cv: HTMLCanvasElement;
    g: CanvasRenderingContext2D;
    state: string;
    p: number;
    target: number;
    settle: number;
    t: number;
    reduce: MediaQueryList;
    frame(now: any): void;
    set(state: any, progress: any): void;
    stop(): void;
    raf: number;
    last: any;
    #private;
}
