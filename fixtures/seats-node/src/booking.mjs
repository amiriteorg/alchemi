export async function reserve(seats) {
  if (seats < 0) throw new RangeError("Choose a positive seat count");
  return seats * 5;
}
