import { price } from "./price.js";
export function total() { return price(2); }
router.post("/PRIVATE_ROUTE", total);
