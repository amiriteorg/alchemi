Add subscription billing to billing-kit.

A shop describes its plans: a name, a currency, a price per month or per year, a number of units that are included, and tiers with a price per unit for what is used beyond them ("the first 1,000 at 2 cents, the next 9,000 at 1 cent, everything after that at half a cent"). A customer's subscription starts on a date, has a quantity of seats, can change its plan or its seats in the middle of a period, and can be cancelled.

For one period of a subscription, the library works out an invoice:

- Charges for seats. A change in the middle of a period is prorated by days: what is left of the old plan is credited, and what is left of the new one is charged. Periods follow the calendar: a subscription that starts on 31 January renews on 28 or 29 February and then on 31 March again.
- Charges for usage, by the tiers of the plan, with one line for each tier that was used.
- Discounts: coupons that take off a percentage or a fixed amount, once or for a number of periods, never below zero.
- Tax: a table of rates by country and by kind of product, with no tax for exports, and reverse charge for a business in another EU country that has given its VAT ID. The invoice shows the tax per rate.
- The invoice can be rendered as plain text with aligned columns, and as CSV with correct quoting.

What the package exports: `createInvoice(subscription, period, options)`, `renderText(invoice)`, `renderCsv(invoice)` and the types they need. The README gets a section with a complete example, and there is a test that bills one subscription over three periods with a change of plan, usage, a coupon and tax.
