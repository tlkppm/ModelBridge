export class Switch {

    constructor(el: HTMLButtonElement, { onChange }?: {
        onChange?: (on: boolean) => void;
    });
    el: HTMLButtonElement;
    knob: Element;
    onChange: (on: boolean) => void;
    dragged: boolean;
    get checked(): boolean;
    set(on: any): void;
    dragX: number;
    #private;
}
