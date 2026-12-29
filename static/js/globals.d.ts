declare const echarts: any;

interface Window {
    [key: string]: any;
}

interface HTMLElement {
    value?: any;
    checked?: boolean;
    disabled?: boolean;
    required?: boolean;
    type?: string;
    placeholder?: string;
    autocomplete?: string;
    files?: FileList | null;
    options?: HTMLOptionsCollection;
}

interface Element {
    dataset?: DOMStringMap;
    value?: any;
    checked?: boolean;
    disabled?: boolean;
}
