export function selfReturning() {
    return selfReturning;
}

export const selfObj = {
    getSelf() {
        return this;
    },
};
