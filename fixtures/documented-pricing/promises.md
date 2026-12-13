# Studio pricing

## Features

- Standard seats cost five credits each.

  ```js
  import { price } from "./src/price.mjs";
  price(9); // => 45
  ```

- Team seats cost four credits each.

  ```js
  import { price } from "./src/price.mjs";
  price(11); // => 44
  ```

- [x] Team discounts start at exactly ten seats.
