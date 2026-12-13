function updateRecord() { return true; }
app.put("/PRIVATE_ROUTE", updateRecord);
app.put("/PRIVATE_CONTROL", authorize, updateRecord);
app.put("/PRIVATE_DYNAMIC", unresolved);
