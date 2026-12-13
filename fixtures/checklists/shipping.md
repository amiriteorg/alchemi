# Parcel Counter

## Acceptance criteria

- [x] `POST-1` Orders below $50 cost $5 to ship
- [x] `POST-2` Free shipping starts at $50

  | Module | Export | Args | Expect |
  | --- | --- | --- | --- |
  | src/cart.mjs | total | [50] | 50 |
