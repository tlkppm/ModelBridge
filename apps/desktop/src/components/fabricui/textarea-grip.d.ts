export class TextareaGrip {

    constructor(textarea: HTMLTextAreaElement, grip: HTMLElement);
    t: HTMLTextAreaElement;
    grip: HTMLElement;
    dots: SVGCircleElement[];
    reduce: MediaQueryList;
    h: {
        x: number;
        v: number;
    };
    hTo: any;
    held: {
        x: number;
        v: number;
    };
    lag: {
        x: number;
        v: number;
    }[];
    drag: {
        id: any;
        y0: any;
        h0: any;
        real: any;
    };
    tap: number;
    raf: number;
    last: number;
    naturalH: number;
    cur: any;
    cursor: string;
    destroy(): void;
    #private;
}
