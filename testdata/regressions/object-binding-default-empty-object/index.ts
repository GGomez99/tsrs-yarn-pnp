type Payload = { item?: { a?: string; b?: number } };

const cb: (arg: Payload) => [string | undefined, number | undefined] = ({ item: { a, b } = {} }) => [a, b];

function annotated({ a, b }: { a?: string; b?: number } = {}) {
    return [a, b];
}

function untyped({ a, b = 1 } = {}) {
    return [a, b];
}

export { cb, annotated, untyped };
