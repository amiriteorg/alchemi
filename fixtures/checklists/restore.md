# Draft editor

- [x] `RESTORE` The saved title survives a reload

  ```journey
  Given I open "index.html" on desktop and mobile
  When I fill label "Title" with "Spring notes" and verify on reload
  And I click button "Save draft"
  Then status "Draft state" changes from "Unsaved" to "Saved"
  ```
