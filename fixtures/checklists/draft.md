# Draft editor

- [x] `SAVE` The save button updates the draft indicator

  ```journey
  Given I open "index.html" on desktop and mobile
  When I fill label "Title" with "Spring notes"
  And I click button "Save draft"
  Then status "Draft state" changes from "Unsaved" to "Saved"
  ```
