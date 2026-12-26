# Plays

A theatre library to read by part, and to learn lines from.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/front.png" alt="The first page"><br>The first page</td>
<td width="50%" valign="top"><img width="300" src="screenshots/scene.png" alt="A scene"><br>A scene</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/learn-covered.png" alt="Learning a part with the lines covered"><br>Learning a part with the lines covered</td>
<td width="50%" valign="top"><img width="300" src="screenshots/company.png" alt="Plays for a company of a given size"><br>Plays for a company of a given size</td>
</tr>
</table>

## What it does

- 346 plays, from Sophocles to Susan Glaspell. Six are on the reader already:
  Hamlet, A Midsummer Night's Dream, The Importance of Being Earnest, Lady
  Windermere's Fan, Ghosts and Hedda Gabler. The others are fetched from
  Project Gutenberg the first time each is opened, and stay on the reader.
- **By company** lists the plays that so many men and so many women can cast
  without anybody taking two parts, by length and by kind.
- **Scenes for two** lists stretches where exactly two people speak: 2,919 of
  them, by length, for two women, two men, or a man and a woman.
- **Speeches** lists the longest speeches of each play: 1,948 of them, for
  women or for men, by length.
- The title page of a play names its persons with the number of speeches each
  one has. Tap a name to take the part, and its speeches are marked.
- **My lines and cues** leaves out everything but the part's own speeches, the
  words each one answers, and the directions around them.
- **Learn lines** sets the cue in large type and leaves a blank for every word
  of the line, as wide as the word. Tap a blank to uncover one word, or ask
  for the first letters, or for the line. A long speech is taken a few lines at
  a time. Mark a line to go over again and it comes back in a round of its own.
- Your place, part and marked lines are kept for every play.

## How to use it

Tap a play and then a person, or **Read**. Tap the sides of the page to turn
it, or use the page buttons. Tap the middle of the page, or the dots at the top
right, for the text size, the parts, the scenes and learning.

A scene for two or a speech has a page of its own, with **Read it** and
**Learn**. A scene can be learned as either of the two.

While learning, forward on a reader with page buttons shows the line and then
goes on to the next one, and back goes to the one before.

## Your own script

```sh
kobo send FILE --to plays
```

FILE can be plain text, Fountain or EPUB, up to 4 MB. Each speech has to begin
with its speaker, in one of these ways:

```text
HAMLET.                   HAMLET. To be, or not to be.
To be, or not to be.      Hamlet: To be, or not to be.
```

Lines that begin ACT or SCENE become the list of scenes. So do the scene
headings of a screenplay. Anything the app cannot place is kept and set as a
stage direction. A file with no speakers in it is refused, and the app says
so.

To take a script off the reader, open it, open the menu and choose
**Remove**. The same button takes off a play that was fetched.

## Where the numbers come from

Everything that is counted was counted by `make/check.rs`, which reads every
text with the rules the app itself uses on the reader. No play is on the list
unless it came through these checks:

- the acts are all there, and at least two people speak;
- no more than one speech in 200 is a direction, or holds the start of
  somebody else's speech;
- no more than 2 in 100 speeches belong to a name that is heard once and that
  nobody could place as a person;
- no more than 15 in 100 letters are in paragraphs without a mark of their own.
  Most of those are long speeches in several paragraphs. The four plays with
  more than 9 were looked at by eye.

The last run read 342 plays and refused two: Love's Comedy, where seven
speeches sat inside others, and Lithend, where six names could not be placed.
Some others were dropped before that because their files could not be read
well, among them Chantecler, L'Aiglon, War Brides, The Beggar's Opera, The
Busy Body, Chitra and Sakoontala. They are not in `make/plays.tsv`.

- Minutes are the words spoken at 150 a minute, without the time for what is
  done on the stage.
- A company counts the parts with two speeches or more. Whether a part is a man
  or a woman was taken from its name and from the edition's list of persons,
  and by eye where neither says. A messenger, a spirit or a voice is counted
  for anybody. Parts are counted as they are printed: in Shakespeare's own
  theatre one actor took several, and in yours one can.
- Scenes for two have at least eight speeches and 150 words, and speeches at
  least 120 words. A Greek chorus counts as a crowd, and is in neither list. Up to
  twelve scenes and ten speeches are listed for a play.

## Sources and licences

All the texts are in the public domain in the United States and come from
Project Gutenberg. That includes the 29 plays by Bernard Shaw, which are only
the ones that are free there.

Elsewhere some are still in copyright. In most countries that is so until 70
years after the death of the author and of the translator. It covers the plays
of Lord Dunsany, W. Somerset Maugham and Harold Brighouse, and Gilbert Murray's
translations. The rule where you live is the one that counts, and some
countries are longer: Shaw died in 1950. The app does not check this for you.

The title page of each play gives its Project Gutenberg number.

Prefaces, footnotes, page numbers and Gutenberg's own notices are left out,
straight quotation marks are set as curly ones, and no word is changed. The
words after a person's name come from the list of persons in the same edition,
shortened.

The six plays that come with the app are made by `make/build.py`. The others
are fetched as they are, and read on the reader. `make/fetch.sh` brings all the
texts over for `make/check.rs`, `make/plays.tsv` is the list, and
`make/same.tsv` and `make/persons.tsv` are its tables of names.

| Play | Author | Translator | Gutenberg number |
| --- | --- | --- | --- |
| Hamlet | William Shakespeare |  | 1524 |
| A Midsummer Night’s Dream | William Shakespeare |  | 1514 |
| The Importance of Being Earnest | Oscar Wilde |  | 844 |
| Lady Windermere’s Fan | Oscar Wilde |  | 790 |
| Ghosts | Henrik Ibsen | William Archer | 8121 |
| Hedda Gabler | Henrik Ibsen | Edmund Gosse and William Archer | 4093 |
| Henry VI, Part One | William Shakespeare |  | 1500 |
| Henry VI, Part Two | William Shakespeare |  | 1501 |
| Henry VI, Part Three | William Shakespeare |  | 1502 |
| Richard III | William Shakespeare |  | 1503 |
| The Comedy of Errors | William Shakespeare |  | 1504 |
| Titus Andronicus | William Shakespeare |  | 1507 |
| The Taming of the Shrew | William Shakespeare |  | 1508 |
| The Two Gentlemen of Verona | William Shakespeare |  | 1509 |
| Love’s Labour’s Lost | William Shakespeare |  | 1510 |
| King John | William Shakespeare |  | 1511 |
| Richard II | William Shakespeare |  | 1512 |
| Romeo and Juliet | William Shakespeare |  | 1513 |
| The Merchant of Venice | William Shakespeare |  | 1515 |
| Henry IV, Part One | William Shakespeare |  | 1516 |
| The Merry Wives of Windsor | William Shakespeare |  | 1517 |
| Henry IV, Part Two | William Shakespeare |  | 1518 |
| Much Ado About Nothing | William Shakespeare |  | 1519 |
| Henry V | William Shakespeare |  | 1521 |
| Julius Caesar | William Shakespeare |  | 1522 |
| As You Like It | William Shakespeare |  | 1523 |
| Twelfth Night | William Shakespeare |  | 1526 |
| Troilus and Cressida | William Shakespeare |  | 1528 |
| All’s Well That Ends Well | William Shakespeare |  | 1529 |
| Measure for Measure | William Shakespeare |  | 1530 |
| Othello | William Shakespeare |  | 1531 |
| King Lear | William Shakespeare |  | 1532 |
| Macbeth | William Shakespeare |  | 1533 |
| Antony and Cleopatra | William Shakespeare |  | 1534 |
| Coriolanus | William Shakespeare |  | 1535 |
| Timon of Athens | William Shakespeare |  | 1536 |
| Pericles | William Shakespeare |  | 1537 |
| Cymbeline | William Shakespeare |  | 1538 |
| The Winter’s Tale | William Shakespeare |  | 1539 |
| The Tempest | William Shakespeare |  | 1540 |
| Henry VIII | William Shakespeare |  | 1541 |
| Doctor Faustus | Christopher Marlowe |  | 779 |
| The Jew of Malta | Christopher Marlowe |  | 901 |
| Tamburlaine the Great, Part One | Christopher Marlowe |  | 1094 |
| Tamburlaine the Great, Part Two | Christopher Marlowe |  | 1589 |
| Edward the Second | Christopher Marlowe |  | 20288 |
| The Spanish Tragedy | Thomas Kyd |  | 35330 |
| The Duchess of Malfi | John Webster |  | 2232 |
| The White Devil | John Webster |  | 12915 |
| Every Man in His Humour | Ben Jonson |  | 5333 |
| Epicoene, or The Silent Woman | Ben Jonson |  | 4011 |
| Volpone | Ben Jonson |  | 4039 |
| The Alchemist | Ben Jonson |  | 4081 |
| The Double-Dealer | William Congreve |  | 1191 |
| The Way of the World | William Congreve |  | 1292 |
| Love for Love | William Congreve |  | 1244 |
| The Old Bachelor | William Congreve |  | 1192 |
| She Stoops to Conquer | Oliver Goldsmith |  | 383 |
| The School for Scandal | Richard Brinsley Sheridan |  | 1929 |
| The Rivals | Richard Brinsley Sheridan |  | 24761 |
| St. Patrick’s Day | Richard Brinsley Sheridan |  | 6707 |
| A Woman of No Importance | Oscar Wilde |  | 854 |
| The Duchess of Padua | Oscar Wilde |  | 875 |
| An Ideal Husband | Oscar Wilde |  | 885 |
| Salomé | Oscar Wilde |  | 42704 |
| Vera, or The Nihilists | Oscar Wilde |  | 26494 |
| Misalliance | Bernard Shaw |  | 943 |
| Mrs. Warren’s Profession | Bernard Shaw |  | 1097 |
| You Never Can Tell | Bernard Shaw |  | 2175 |
| Man and Superman | Bernard Shaw |  | 3328 |
| Caesar and Cleopatra | Bernard Shaw |  | 3329 |
| Captain Brassbound’s Conversion | Bernard Shaw |  | 3418 |
| O’Flaherty V.C. | Bernard Shaw |  | 3484 |
| Annajanska, the Bolshevik Empress | Bernard Shaw |  | 3485 |
| The Inca of Perusalem | Bernard Shaw |  | 3486 |
| Augustus Does His Bit | Bernard Shaw |  | 3487 |
| Great Catherine | Bernard Shaw |  | 3488 |
| Heartbreak House | Bernard Shaw |  | 3543 |
| How He Lied to Her Husband | Bernard Shaw |  | 3544 |
| John Bull’s Other Island | Bernard Shaw |  | 3612 |
| Arms and the Man | Bernard Shaw |  | 3618 |
| The Devil’s Disciple | Bernard Shaw |  | 3638 |
| Major Barbara | Bernard Shaw |  | 3790 |
| Pygmalion | Bernard Shaw |  | 3825 |
| Overruled | Bernard Shaw |  | 3830 |
| Androcles and the Lion | Bernard Shaw |  | 4003 |
| Candida | Bernard Shaw |  | 4023 |
| The Man of Destiny | Bernard Shaw |  | 4024 |
| The Doctor’s Dilemma | Bernard Shaw |  | 5070 |
| The Philanderer | Bernard Shaw |  | 5071 |
| Getting Married | Bernard Shaw |  | 5604 |
| Fanny’s First Play | Bernard Shaw |  | 5698 |
| The Shewing-up of Blanco Posnet | Bernard Shaw |  | 5722 |
| Press Cuttings | Bernard Shaw |  | 5723 |
| Saint Joan | Bernard Shaw |  | 76323 |
| Riders to the Sea | J. M. Synge |  | 994 |
| The Playboy of the Western World | J. M. Synge |  | 1240 |
| The Well of the Saints | J. M. Synge |  | 1241 |
| The Tinker’s Wedding | J. M. Synge |  | 1328 |
| In the Shadow of the Glen | J. M. Synge |  | 1618 |
| Deirdre of the Sorrows | J. M. Synge |  | 1922 |
| The Countess Cathleen | W. B. Yeats |  | 5167 |
| The Land of Heart’s Desire | W. B. Yeats |  | 5168 |
| The Hour-Glass | W. B. Yeats |  | 7448 |
| Rosmersholm | Henrik Ibsen | R. Farquharson Sharp | 2289 |
| Pillars of Society | Henrik Ibsen | R. Farquharson Sharp | 2296 |
| An Enemy of the People | Henrik Ibsen | R. Farquharson Sharp | 2446 |
| A Doll’s House | Henrik Ibsen | R. Farquharson Sharp | 2542 |
| The Lady from the Sea | Henrik Ibsen | Eleanor Marx-Aveling | 2765 |
| The Master Builder | Henrik Ibsen | Edmund Gosse and William Archer | 4070 |
| When We Dead Awaken | Henrik Ibsen | William Archer | 4782 |
| Little Eyolf | Henrik Ibsen | William Archer | 7942 |
| John Gabriel Borkman | Henrik Ibsen | William Archer | 18792 |
| The Wild Duck | Henrik Ibsen | Eleanor Marx-Aveling | 73631 |
| The Vikings of Helgeland | Henrik Ibsen | William Archer | 19205 |
| There Are Crimes and Crimes | August Strindberg | Edwin Björkman | 4970 |
| Swan Song | Anton Chekhov | Marian Fell | 1753 |
| The Sea-Gull | Anton Chekhov | Marian Fell | 1754 |
| Ivanoff | Anton Chekhov | Marian Fell | 1755 |
| Uncle Vanya | Anton Chekhov | Marian Fell | 1756 |
| The Inspector-General | Nikolai Gogol | Thomas Seltzer | 3735 |
| The Storm | Alexander Ostrovsky | Constance Garnett | 7991 |
| Phaedra | Jean Racine | Robert Bruce Boswell | 1977 |
| Tartuffe | Molière | Curtis Hidden Page | 2027 |
| Sganarelle | Molière | Henri van Laun | 6681 |
| The School for Husbands | Molière | Henri van Laun | 6742 |
| The Miser | Molière | Charles Heron Wall | 6923 |
| The Blunderer | Molière | Henri van Laun | 6563 |
| Monsieur de Pourceaugnac | Molière | Charles Heron Wall | 7009 |
| The Learned Women | Molière | Charles Heron Wall | 8772 |
| The Impostures of Scapin | Molière | Charles Heron Wall | 8776 |
| The Imaginary Invalid | Molière | Charles Heron Wall | 9070 |
| The Shopkeeper Turned Gentleman | Molière | Charles Heron Wall | 7279 |
| The Pretentious Young Ladies | Molière | Henri van Laun | 6562 |
| The Flying Doctor | Molière | Charles Heron Wall | 27072 |
| The Cid | Pierre Corneille | Roscoe Mongan | 14954 |
| Polyeucte | Pierre Corneille | Thomas Constable | 2543 |
| Cyrano de Bergerac | Edmond Rostand | Gladys Thomas and Mary F. Guillemard | 1254 |
| The Romancers | Edmond Rostand | Barrett H. Clark | 17581 |
| Faust, Part One | Johann Wolfgang von Goethe | Charles T. Brooks | 14460 |
| Egmont | Johann Wolfgang von Goethe | Anna Swanwick | 1945 |
| Iphigenia in Tauris | Johann Wolfgang von Goethe | Anna Swanwick | 15850 |
| Wilhelm Tell | Friedrich Schiller | Theodore Martin | 2782 |
| The Robbers | Friedrich Schiller | an unnamed hand | 6782 |
| Love and Intrigue | Friedrich Schiller | an unnamed hand | 6784 |
| Don Carlos | Friedrich Schiller | R. D. Boylan | 6789 |
| Mary Stuart | Friedrich Schiller | Joseph Mellish | 6791 |
| The Maid of Orleans | Friedrich Schiller | Anna Swanwick | 6792 |
| Nathan the Wise | Gotthold Ephraim Lessing | William Taylor | 3820 |
| Life Is a Dream | Pedro Calderón de la Barca | Edward FitzGerald | 2587 |
| Agamemnon | Aeschylus | Gilbert Murray | 14417 |
| Oedipus, King of Thebes | Sophocles | Gilbert Murray | 27673 |
| Medea | Euripides | Gilbert Murray | 35451 |
| The Bacchae | Euripides | Gilbert Murray | 35173 |
| The Trojan Women | Euripides | Gilbert Murray | 35171 |
| Alcestis | Euripides | Gilbert Murray | 10523 |
| Electra | Euripides | Gilbert Murray | 14322 |
| Iphigenia in Tauris | Euripides | Gilbert Murray | 5063 |
| The Clouds | Aristophanes | the Athenian Society | 8688 |
| The Hairy Ape | Eugene O’Neill |  | 4015 |
| Anna Christie | Eugene O’Neill |  | 4025 |
| Beyond the Horizon | Eugene O’Neill |  | 58569 |
| The Straw | Eugene O’Neill |  | 22638 |
| Gold | Eugene O’Neill |  | 72442 |
| The First Man | Eugene O’Neill |  | 4026 |
| The Admirable Crichton | J. M. Barrie |  | 3490 |
| Dear Brutus | J. M. Barrie |  | 4021 |
| What Every Woman Knows | J. M. Barrie |  | 5654 |
| Quality Street | J. M. Barrie |  | 31266 |
| Mr. Pim Passes By | A. A. Milne |  | 7310 |
| Belinda | A. A. Milne |  | 6992 |
| The Silver Box | John Galsworthy |  | 2906 |
| Strife | John Galsworthy |  | 2908 |
| Justice | John Galsworthy |  | 2911 |
| The Skin Game | John Galsworthy |  | 2917 |
| The First and the Last | John Galsworthy |  | 2918 |
| The Little Man | John Galsworthy |  | 2919 |
| Loyalties | John Galsworthy |  | 4765 |
| Hobson’s Choice | Harold Brighouse |  | 6347 |
| Aria da Capo | Edna St. Vincent Millay |  | 5790 |
| R.U.R. | Karel Čapek | Paul Selver and Nigel Playfair | 59112 |
| The Post Office | Rabindranath Tagore | Devabrata Mukerjea | 6523 |
| All for Love | John Dryden |  | 2062 |
| Venice Preserved | Thomas Otway |  | 21515 |
| The Beaux’ Stratagem | George Farquhar |  | 21334 |
| The Recruiting Officer | George Farquhar |  | 37012 |
| The Second Mrs. Tanqueray | Arthur Wing Pinero |  | 40736 |
| The Magistrate | Arthur Wing Pinero |  | 41750 |
| Dandy Dick | Arthur Wing Pinero |  | 40700 |
| Trelawny of the “Wells” | Arthur Wing Pinero |  | 47561 |
| Box and Cox | John Maddison Morton |  | 42523 |
| A Desperate Game | John Maddison Morton |  | 45628 |
| How to Settle Accounts with Your Laundress | J. Stirling Coyne |  | 49728 |
| Betsy Baker | John Maddison Morton |  | 64794 |
| The Game of Chess | Kenneth Sawyer Goodman |  | 63660 |
| Thursday Evening | Christopher Morley |  | 51984 |
| In Honour Bound | Sydney Grundy |  | 41369 |
| The Blue Bird | Maurice Maeterlinck | Alexander Teixeira de Mattos | 8606 |
| He Who Gets Slapped | Leonid Andreyev | Gregory Zilboorg | 37961 |
| The Power of Darkness | Leo Tolstoy | Louise and Aylmer Maude | 26661 |
| The First Distiller | Leo Tolstoy | Louise and Aylmer Maude | 26662 |
| The Live Corpse | Leo Tolstoy | Louise and Aylmer Maude | 26664 |
| Fruits of Culture | Leo Tolstoy | Louise and Aylmer Maude | 26663 |
| The Awakening of Spring | Frank Wedekind | Francis J. Ziegler | 35242 |
| The Circle | W. Somerset Maugham |  | 42395 |
| Exiles | James Joyce |  | 55945 |
| Rachel | Angelina Weld Grimké |  | 65112 |
| Votes for Women | Elizabeth Robins |  | 43502 |
| Waste | Harley Granville-Barker |  | 15788 |
| Miss Civilization | Richard Harding Davis |  | 1742 |
| The Grand Cham’s Diamond | Allan Monkhouse |  | 64562 |
| The Melting-Pot | Israel Zangwill |  | 23893 |
| Spreading the News | Lady Gregory |  | 41653 |
| Hyacinth Halvey | Lady Gregory |  | 41653 |
| The Rising of the Moon | Lady Gregory |  | 41653 |
| The Jackdaw | Lady Gregory |  | 41653 |
| The Workhouse Ward | Lady Gregory |  | 41653 |
| The Travelling Man | Lady Gregory |  | 41653 |
| The Gaol Gate | Lady Gregory |  | 41653 |
| The Bogie Men | Lady Gregory |  | 11749 |
| Coats | Lady Gregory |  | 11749 |
| Damer’s Gold | Lady Gregory |  | 11749 |
| Trifles | Susan Glaspell |  | 10623 |
| The Outside | Susan Glaspell |  | 10623 |
| The Verge | Susan Glaspell |  | 10623 |
| Inheritors | Susan Glaspell |  | 10623 |
| The People | Susan Glaspell |  | 59432 |
| Close the Book | Susan Glaspell |  | 59432 |
| Woman’s Honor | Susan Glaspell |  | 59432 |
| Bernice | Susan Glaspell |  | 59432 |
| Suppressed Desires | Susan Glaspell and George Cram Cook |  | 59432 |
| Tickless Time | Susan Glaspell and George Cram Cook |  | 59432 |
| The Clod | Lewis Beach |  | 3068 |
| Helena’s Husband | Philip Moeller |  | 3068 |
| Hall-Marked | John Galsworthy |  | 5060 |
| Defeat | John Galsworthy |  | 5060 |
| The Sun | John Galsworthy |  | 5060 |
| Punch and Go | John Galsworthy |  | 5060 |
| Wurzel-Flummery | A. A. Milne |  | 7805 |
| The Lucky One | A. A. Milne |  | 7805 |
| The Boy Comes Home | A. A. Milne |  | 7805 |
| The Red Feathers | A. A. Milne |  | 7805 |
| The Gods of the Mountain | Lord Dunsany |  | 41311 |
| The Golden Doom | Lord Dunsany |  | 41311 |
| King Argimenes and the Unknown Warrior | Lord Dunsany |  | 41311 |
| The Glittering Gate | Lord Dunsany |  | 41311 |
| The Lost Silk Hat | Lord Dunsany |  | 41311 |
| The Laughter of the Gods | Lord Dunsany |  | 11283 |
| The Queen’s Enemies | Lord Dunsany |  | 11283 |
| The Tents of the Arabs | Lord Dunsany |  | 11283 |
| A Night at an Inn | Lord Dunsany |  | 11283 |
| Cheezo | Lord Dunsany |  | 19393 |
| A Good Bargain | Lord Dunsany |  | 19393 |
| Fame and the Poet | Lord Dunsany |  | 19393 |
| The King’s Threshold | W. B. Yeats |  | 41102 |
| On Baile’s Strand | W. B. Yeats |  | 41102 |
| The Unicorn from the Stars | W. B. Yeats and Lady Gregory |  | 26144 |
| Cathleen ni Houlihan | W. B. Yeats and Lady Gregory |  | 26144 |
| A Florentine Tragedy | Oscar Wilde |  | 1308 |
| The Father | August Strindberg | Edith and Warner Oland | 8499 |
| The Outlaw | August Strindberg | Edith and Warner Oland | 8499 |
| Miss Julia | August Strindberg | Edwin Björkman | 14347 |
| Creditors | August Strindberg | Edwin Björkman | 14347 |
| Pariah | August Strindberg | Edwin Björkman | 14347 |
| Swanwhite | August Strindberg | Edwin Björkman | 44233 |
| Simoom | August Strindberg | Edwin Björkman | 44233 |
| Debit and Credit | August Strindberg | Edwin Björkman | 44233 |
| The Thunderstorm | August Strindberg | Edwin Björkman | 44233 |
| On the High Road | Anton Chekhov | Julius West | 7986 |
| The Proposal | Anton Chekhov | Julius West | 7986 |
| The Wedding | Anton Chekhov | Julius West | 7986 |
| The Bear | Anton Chekhov | Julius West | 7986 |
| A Tragedian in Spite of Himself | Anton Chekhov | Julius West | 7986 |
| The Anniversary | Anton Chekhov | Julius West | 7986 |
| The Three Sisters | Anton Chekhov | Julius West | 7986 |
| The Cherry Orchard | Anton Chekhov | Julius West | 7986 |
| The Knights | Aristophanes | the Athenian Society | 8688 |
| The Acharnians | Aristophanes | the Athenian Society | 8688 |
| Peace | Aristophanes | the Athenian Society | 8688 |
| Lysistrata | Aristophanes | the Athenian Society | 8688 |
| The Wasps | Aristophanes | the Athenian Society | 8689 |
| The Birds | Aristophanes | the Athenian Society | 8689 |
| The Frogs | Aristophanes | the Athenian Society | 8689 |
| Plutus | Aristophanes | the Athenian Society | 8689 |
| The Thesmophoriazusae | Aristophanes | the Athenian Society | 8689 |
| The Ecclesiazusae | Aristophanes | the Athenian Society | 8689 |
| Aias | Sophocles | Lewis Campbell | 14484 |
| Electra | Sophocles | Lewis Campbell | 14484 |
| The Trachinian Maidens | Sophocles | Lewis Campbell | 14484 |
| Philoctetes | Sophocles | Lewis Campbell | 14484 |
| Oedipus at Colonus | Sophocles | F. Storr | 31 |
| Antigone | Sophocles | F. Storr | 31 |
| The Libation-Bearers | Aeschylus | E. D. A. Morshead | 8604 |
| The Furies | Aeschylus | E. D. A. Morshead | 8604 |
| The Suppliant Maidens | Aeschylus | E. D. A. Morshead | 8714 |
| The Persians | Aeschylus | E. D. A. Morshead | 8714 |
| The Seven Against Thebes | Aeschylus | E. D. A. Morshead | 8714 |
| Prometheus Bound | Aeschylus | E. D. A. Morshead | 8714 |
| Hippolytus | Euripides | Gilbert Murray | 8418 |
| The Philosopher of Butterbiggens | Harold Chapin |  | 16435 |
| Tides | George Middleton |  | 16435 |
| Campbell of Kilmhor | J. A. Ferguson |  | 16435 |
| The Knave of Hearts | Louise Saunders |  | 16435 |
| The Captain of the Gate | Beulah Marie Dix |  | 16435 |
| Lonesome-Like | Harold Brighouse |  | 16435 |
| The Twelve-Pound Look | J. M. Barrie |  | 37970 |
| Tradition | George Middleton |  | 37970 |
| The Exchange | Althea Thurston |  | 37970 |
| Sam Average | Percy MacKaye |  | 37970 |
| The Gazing Globe | Eugene Pillot |  | 37970 |
| The Last Straw | Bosworth Crocker |  | 37970 |
| Manikin and Minikin | Alfred Kreymborg |  | 37970 |
| Moonshine | Arthur Hopkins |  | 37970 |
| Modesty | Paul Hervieu | Barrett H. Clark | 37970 |
| The Deacon’s Hat | Jeannette Marks |  | 37970 |
| Where But in America | Oscar M. Wolff |  | 37970 |
| A Dollar | David Pinski |  | 37970 |
| The Diabolical Circle | Beulah Bornstead |  | 37970 |
| The Far-Away Princess | Hermann Sudermann |  | 37970 |
| Madonna Dianora | Hugo von Hofmannsthal | Harriet Betty Boas | 36984 |
| Literature | Arthur Schnitzler | Pierre Loving | 36984 |
| The Intruder | Maurice Maeterlinck |  | 36984 |
| Monsieur Lamblin | George Ancey | Barrett H. Clark | 36984 |
| Françoise’ Luck | Georges de Porto-Riche | Barrett H. Clark | 36984 |
| The Little Stone House | George Calderon |  | 36984 |
| Mary’s Wedding | Gilbert Cannan |  | 36984 |
| The Baby Carriage | Bosworth Crocker |  | 36984 |
| The Pierrot of the Minute | Ernest Dowson |  | 36984 |
| The Constant Lover | St. John Hankin |  | 36984 |
| The Rights of the Soul | Giuseppe Giacosa |  | 36984 |
| His Widow’s Husband | Jacinto Benavente | John Garrett Underhill | 36984 |
| A Sunny Morning | Serafín and Joaquín Álvarez Quintero | Lucretia Xavier Floyd | 36984 |
| Autumn Fires | Gustav Wied | Benjamin F. Glazer | 36984 |
| The Slave with Two Faces | Mary Carolyn Davies |  | 36984 |
| Mansions | Hildegarde Flanner |  | 36984 |
| The Pot Boiler | Alice Gerstenberg |  | 36984 |
| Enter the Hero | Theresa Helburn |  | 36984 |
| Another Way Out | Lawrence Langner |  | 36984 |
| The Shadowed Star | Mary MacMillan |  | 36984 |
| Ile | Eugene O’Neill |  | 36984 |
| Sham | Frank G. Tompkins |  | 36984 |
| The Medicine Show | Stuart Walker |  | 36984 |
| For All Time | Rita Wellman |  | 36984 |
| The Finger of God | Percival Wilde |  | 36984 |
| The Critic | Richard Brinsley Sheridan |  | 7108 |
| A Trip to Scarborough | Richard Brinsley Sheridan |  | 7108 |

## Limits

- The first opening of a play needs Wi-Fi and brings over between 9 and 392 KB.
- Speeches can be marked for one part at a time in each play. Choosing another
  part clears the lines marked to go over again.
- The app shows lines. It does not listen to you say them.
- Lines spoken by a crowd ("All") belong to no part.
- PDF scripts are not read.
