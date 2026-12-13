# Library fees

Returning a book on day seven is free. The first late day costs two credits.

```pycon
>>> from library.checkout import quote
>>> quote(7)
{'fee': 0}
>>> quote(8)
{'fee': 2}
```
