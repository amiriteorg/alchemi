# Draft editor

- [x] `RETURN` The saved title survives a browser restart

  ```journey
  Given I open "index.html" on desktop and mobile
  When I fill label "Title" with "Spring notes" and verify on restart
  And I click button "Save draft"
  Then status "Draft state" changes from "Unsaved" to "Saved"
  ```
