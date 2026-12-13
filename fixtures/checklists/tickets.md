# Ticket counter

- [x] `TICKETS` Three tickets at $12 each cost $36

  ```journey
  Given I open "index.html" on desktop and mobile
  When I fill "quantity" with "3"
  And I click "calculate"
  Then "amount" shows "$36"
  ```
