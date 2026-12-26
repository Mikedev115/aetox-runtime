export const dev = () => import.meta.env.DEV
export const mode = () => import.meta.env.MODE
export const own = () => [import.meta.env.VITE_THING, process.env.VITE_THING]
export const node = () => process.env.NODE_ENV
