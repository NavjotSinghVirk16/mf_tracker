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
    min?: string;
    max?: string;
    href?: string;
    src?: string;
    placeholder?: string;
    autocomplete?: string;
    files?: FileList | null;
    options?: HTMLOptionsCollection;
}

interface EventTarget {
    closest?(selector: string): Element | null;
}

interface Element {
    dataset?: DOMStringMap;
    value?: any;
    checked?: boolean;
    disabled?: boolean;
    min?: string;
    max?: string;
}

declare var rqScChart: HTMLElement;
declare var rqScTax: HTMLElement;
declare var rqScTx: HTMLElement;
declare var rqScExport: HTMLElement;
declare var approveRequesterId: HTMLElement;
declare var approveModalSubtitle: HTMLElement;
declare var apScChart: HTMLElement;
declare var apScTax: HTMLElement;
declare var apScTx: HTMLElement;
declare var apScExport: HTMLElement;
declare var approveConfirmUser: HTMLElement;
declare var approveConfirmPass: HTMLElement;
declare var approveModalErr: HTMLElement;
declare var approveShareModal: HTMLElement;
