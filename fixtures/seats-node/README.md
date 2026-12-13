# Seat reservations

## Requirements

- A reservation needs at least one seat.

  ```js
  import { reserve } from "./src/booking.mjs";
  reserve(0); // => throws RangeError
  ```
