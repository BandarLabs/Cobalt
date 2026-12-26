# Recipe Box

Keeps recipes brought from elsewhere, sets them like a page of a cookbook, and
shows one step at a time while you cook.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/step.png" alt="A step while cooking"><br>A step while cooking</td>
<td width="50%" valign="top"><img width="300" src="screenshots/recipe.png" alt="A recipe"><br>A recipe</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/ingredients.png" alt="What it needs"><br>What it needs</td>
<td width="50%" valign="top"><img width="300" src="screenshots/list.png" alt="The recipes"><br>The recipes</td>
</tr>
</table>

## Using it

- **The list** is every recipe from A to Z. **Search** looks in names,
  categories and ingredients. **Categories** lists the ones your recipes have.
- **A recipe** is read a page at a time: ingredients, method and notes.
  **Serves** at the foot changes the amounts. A recipe that does not say how
  many it serves offers ½×, 1×, 1½×, 2× and 3×. An ingredient whose amount
  could not be changed says **as written** after it.
- **Start cooking** shows the method a step to a page, in large type when the
  step is short enough. When a Cooklang recipe says which amounts belong to a
  step, they are under it. **Ingredients** is a list to tick off.
- **A timer** is offered on a step that names a time. Of "10 to 12 minutes" it
  takes the shorter.

The screen is asked to stay on for 45 minutes after each touch while a step or
the ingredients are showing. The app opens again at the recipe and the step
you left.

## Adding recipes

```sh
kobo send FILE --to recipebox
```

FILE can be:

- A **web page** saved from a browser as HTML (`.html`, `.htm`). The recipe is
  read from the schema.org data most recipe sites put in their pages.
- A **Cooklang** recipe (`.cook`).
- A **Paprika export**, of one recipe (`.paprikarecipe`) or many
  (`.paprikarecipes`). The photographs in it are not kept.
- A `.zip` of any of these, or a `.json` file holding schema.org recipe data.

A recipe with the same name and source as one you have takes its place.

## What comes with it

Three recipes from *The Boston Cooking-School Cook Book* by Fannie Merritt
Farmer (Little, Brown, and Company, Boston, 1910; copyright dates 1896 to
1906): Indian Pudding, Soft Molasses Gingerbread and Split Pea Soup. The text
is from [Project Gutenberg ebook 65061](https://www.gutenberg.org/ebooks/65061)
and is in the public domain in the United States. `tools/farmer.py` takes them
out of the book. The words are the book's, and only the places where one step
ends and the next begins were chosen here. The book gives no servings for
them, so none are shown.

`data/recipes.txt` is under 3 KB.

## Limits

- 3,000 recipes, or 3 MB of them, and files up to 32 MB. An export larger than
  that has to be made in parts, a category at a time.
- A web page without recipe data is refused. The words on the page are not
  guessed at.
- Amounts are changed only when the line begins with one. "1 tin (400 g)"
  becomes "2 tins (400 g)". "Grated rind of ½ lemon" stays as it is.
- The timer shows its message on the screen and makes no sound. If the reader
  goes to sleep, the message is there when it wakes.
- Recipes are not edited on the reader. Links from one recipe to another,
  pan sizes and photographs are not kept.
- Of the YAML at the head of a Cooklang file, single lines and plain lists are
  read.
