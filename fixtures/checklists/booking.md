# Studio hire

- [x] `QUOTE` Preview reflects the chosen duration

  ```journey
  Given I open "index.html" on desktop and mobile
  When I fill label "Hours" with "3"
  And I click button "Preview cost"
  And I wait for status "Estimate"
  Then status "Estimate" shows "$72"
  ```
