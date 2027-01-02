//! The words that say whether a capital letter begins a person.
//!
//! Every list is of ordinary English words, or of names that are places,
//! peoples, times and gods. No list says who is in any one novel.

/// What is known of a word before any book is opened. A word can be several.
pub mod kind {
    /// Said, asked, cried.
    pub const SPEECH: u32 = 1;
    /// What a person does and a town does not.
    pub const ACT: u32 = 1 << 1;
    /// A part of somebody, or something only somebody has.
    pub const OWNED: u32 = 1 << 2;
    /// Brother, wife, friend.
    pub const KIN: u32 = 1 << 3;
    /// Named, called.
    pub const NAMING: u32 = 1 << 4;
    /// In, near, through.
    pub const WHERE: u32 = 1 << 5;
    /// The, a, these.
    pub const ARTICLE: u32 = 1 << 6;
    /// Street, river, castle: what ends the name of a place or a thing.
    pub const SITE: u32 = 1 << 7;
    /// Never a person alone: a month, a country, a god, a city.
    pub const NEVER: u32 = 1 << 8;
    /// Poor, old, dear: in front of a name and no part of it.
    pub const EPITHET: u32 = 1 << 9;
    pub const HE: u32 = 1 << 10;
    pub const SHE: u32 = 1 << 11;
    /// Tall, old, handsome: what an introduction says.
    pub const LOOKS: u32 = 1 << 12;
    /// Begins sentences and is nobody's name.
    pub const PLAIN: u32 = 1 << 13;
    /// To, from, at: before a place or a person.
    pub const TOWARDS: u32 = 1 << 14;
    /// Writers and rulers everybody has heard of. A novel speaks of them
    /// more often than it has them in it.
    pub const FAME: u32 = 1 << 15;
}

/// The words of each kind.
pub const KINDS: [(u32, &str); 16] = [
    (
        kind::SPEECH,
        "said says say asked asks cried cries replied replies answered answers exclaimed \
         whispered muttered murmured shouted returned continued remarked observed added \
         inquired enquired began interrupted repeated declared called screamed growled \
         suggested explained retorted rejoined responded stammered demanded protested \
         ejaculated groaned sobbed gasped insisted spoke speaks told agreed admitted \
         announced urged grumbled pleaded concluded resumed quoth persisted interposed \
         snapped roared yelled faltered drawled echoed assented ventured warned",
    ),
    (
        kind::ACT,
        "smiled nodded laughed sighed frowned blushed grinned shrugged bowed wept coloured \
         flushed trembled shuddered looked looks glanced stared gazed turned rose sat stood \
         walked ran hurried paused hesitated listened heard felt knew thought wondered \
         wished hoped feared loved hated liked wanted believed remembered forgot took gave \
         held put opened drew threw seized caught kissed shook bent leaned leant went came \
         entered left followed sprang jumped started woke awoke slept dined ate drank rode \
         married died lived understood saw noticed perceived watched \
         pressed raised lifted dropped approached advanced retired refused consented \
         promised begged wrote read sent brought made got \
         thinks knows feels sits stands turns comes goes takes sees smiles laughs himself \
         herself arrived kept tried meant found",
    ),
    (
        kind::OWNED,
        "eyes eye face hand hands voice heart arm arms head lips mouth hair cheek cheeks \
         brow shoulder shoulders mind soul feet knees mother father sister brother wife \
         husband son daughter aunt uncle cousin friend friends room bedroom look smile laugh \
         feelings feeling thoughts opinion words tone manner temper answer reply presence \
         absence death life marriage name letter servant maid horse coat hat dress chair \
         side tears attention expression conduct character father's part turn nose ears \
         countenance spirits grandfather grandmother nephew niece lover",
    ),
    (
        kind::KIN,
        "brother sister mother father wife husband son daughter aunt uncle cousin nephew \
         niece friend grandfather grandmother grandson granddaughter servant maid butler \
         footman gardener cook nurse coachman governess tutor widow landlord landlady clerk \
         lawyer partner valet groom housekeeper master mistress comrade companion ward \
         guardian stepmother stepfather stepson lover sweetheart neighbour neighbor boy girl \
         man woman lad lass gentleman lady child baby twin schoolmaster schoolmistress \
         curate vicar rector clergyman doctor surgeon attorney solicitor sergeant steward \
         innkeeper farmer shepherd heir heiress orphan orphans",
    ),
    (kind::NAMING, "named called christened baptised surnamed nicknamed"),
    (
        kind::WHERE,
        "in into near through throughout across around round beyond via outside inside \
         above below reached leaving visit visited quitted quit within between between \
         north south east west environs neighbourhood town city village streets river \
         county road kingdom province port coast parish",
    ),
    (kind::TOWARDS, "to from at towards toward for on"),
    (
        kind::ARTICLE,
        "the a an this that these those every each some any no both two three four several many other another",
    ),
    (
        kind::SITE,
        "street road lane square place terrace crescent avenue alley row court yard house \
         hall park castle abbey priory manor grange lodge cottage villa farm hotel inn tavern \
         arms club theatre bridge gate gates hill hills mount mountain mountains valley river \
         creek lake lakes sea ocean bay cape island islands isle isles harbour harbor port \
         county shire parish town city village station junction church chapel cathedral \
         college school university hospital prison gaol jail bank office company society \
         forest wood woods heath moor common green field fields point head rock rocks falls \
         springs territory state states republic empire kingdom desert plains peninsula canal \
         palace tower barracks fort camp museum library gallery gardens garden market \
         railway line times gazette herald chronicle magazine review journal post bible \
         testament act regiment brigade army navy parliament congress senate league war \
         revolution century day eve night week street's grove dale glen strand strait \
         boulevard rue faubourg quai pont champs corner cross ranch gulch canyon buildings \
         mansions flats chambers club's ship schooner brig bill commons lords assizes \
         chancery exchange temple convent monastery wells beach pass gap ridge head's trail \
         range tribe nation language grammar party association committee department ministry \
         treasury embassy council board",
    ),
    (kind::NEVER, NEVER),
    (
        kind::EPITHET,
        "poor old dear little young good great big honest worthy brave gentle pretty sweet \
         faithful wicked beautiful lovely noble happy unhappy unfortunate late elder younger \
         stout fair jolly silly foolish blessed darling dearest black red white blind long \
         tall fat lean mad gallant simple proud tiny excellent unlucky wretched pious \
         venerable learned illustrious renowned famous",
    ),
    (kind::HE, "he him his himself"),
    (kind::SHE, "she her hers herself"),
    (
        kind::LOOKS,
        "years age aged tall short stout thin handsome beautiful pretty plain ugly clever \
         young old middle-aged elderly fat slender slim dark fair pale grey-haired \
         red-haired hair eyes face figure faced haired bearded beard blue black grey \
         daughter son wife widow widower husband niece nephew cousin sister brother orphan \
         ward uncle aunt friend neighbour neighbor only eldest youngest second elder younger \
         doctor lawyer clergyman rector vicar curate captain colonel merchant banker \
         farmer servant butler housekeeper maid governess tutor schoolmaster professor \
         soldier officer sailor lieutenant clerk partner attorney solicitor baronet earl \
         nobleman gentleman lady woman man girl boy child fellow bachelor spinster heir \
         heiress kind gentle proud rich poor famous known native formerly born lived \
         good-looking good-natured",
    ),
    (kind::PLAIN, PLAIN),
    (kind::FAME, FAME),
];

const NEVER: &str =
    "co daughter january february march april may june july august september october november december \
     sunday monday tuesday wednesday thursday friday saturday christmas easter whitsuntide \
     michaelmas lent advent lammas candlemas martinmas midsummer \
     god lord heaven heavens hell providence almighty saviour savior creator deity devil satan \
     lucifer jesus jes\u{fa}s sant\u{ed}sima santissima christ jehovah allah buddha mahomet \
     mohammed madonna virgin trinity ghost afrit \
     bible gospel scripture scriptures testament genesis exodus koran psalms \
     jupiter jove juno venus mars mercury minerva apollo cupid neptune pluto bacchus \
     vulcan hercules hebe psyche olympus hades styx zeus athena aphrodite ceres saturn uranus \
     nature fate fortune death time love hope truth justice reason fame liberty \
     europe asia africa america australia australasia england scotland ireland wales britain \
     france spain portugal italy germany prussia austria hungary russia poland turkey greece \
     egypt holland belgium flanders denmark sweden norway switzerland bavaria saxony bohemia \
     india china japan persia arabia syria palestine canada mexico brazil peru chili chile \
     cuba jamaica tasmania zealand siberia crimea finland normandy brittany burgundy gascony \
     provence picardy savoy tuscany lombardy sicily corsica sardinia malta cyprus \
     london paris rome vienna berlin moscow petersburg madrid lisbon dublin edinburgh glasgow \
     liverpool manchester birmingham bristol bath brighton oxford cambridge york leeds \
     sheffield portsmouth plymouth southampton dover calais boulogne dieppe havre rouen lyons \
     marseilles bordeaux toulon versailles strasburg brussels antwerp ghent bruges waterloo \
     amsterdam hague geneva lausanne zurich berne milan venice florence naples genoa turin \
     pisa bologna verona padua constantinople athens jerusalem cairo alexandria bombay \
     calcutta madras delhi canton shanghai pekin peking tokyo yokohama sydney melbourne \
     boston philadelphia chicago baltimore richmond charleston savannah orleans louisville \
     cincinnati pittsburgh pittsburg detroit buffalo albany brooklyn harlem manhattan \
     broadway saratoga newport denver francisco toronto montreal quebec halifax \
     california texas virginia carolina kentucky tennessee missouri ohio illinois indiana \
     michigan wisconsin iowa kansas nebraska dakota wyoming montana colorado utah arizona \
     nevada oregon alaska maine vermont hampshire connecticut massachusetts pennsylvania \
     maryland delaware florida alabama mississippi louisiana arkansas oklahoma jersey \
     kent sussex surrey essex suffolk norfolk devon devonshire cornwall somerset \
     somersetshire dorset dorsetshire wiltshire hampshire berkshire oxfordshire \
     buckinghamshire hertfordshire bedfordshire cambridgeshire lincolnshire yorkshire \
     lancashire cheshire derbyshire nottinghamshire leicestershire warwickshire \
     worcestershire gloucestershire herefordshire shropshire staffordshire northumberland \
     cumberland westmoreland \
     thames seine rhine danube tiber nile ganges mississippi hudson atlantic pacific \
     mediterranean baltic adriatic aegean channel alps pyrenees apennines himalayas andes \
     westminster whitehall piccadilly mayfair kensington chelsea bloomsbury hampstead \
     islington greenwich woolwich southwark lambeth holborn cheapside newgate tyburn vauxhall \
     ranelagh eton harrow winchester rugby sandhurst windsor margate ramsgate gravesend \
     welshman welshmen highlander highlanders gipsy gypsy gipsies gypsies cossack cossacks \
     yankee yankees \
     genoese scotsman scotsmen northman northmen uhlans english englishman englishmen englishwoman french frenchman frenchmen frenchwoman german \
     germans italian italians spanish spaniard spaniards russian russians american americans \
     scotch scottish scotchman scot scots irish irishman irishmen welsh dutch dutchman dane \
     danes danish swedish swede norwegian polish pole poles turk turks turkish greek greeks \
     roman romans latin hebrew jew jews jewish jewess arab arabs arabic arabian indian indians \
     chinese chinaman japanese persian african negro negroes negress mexican mexicans canadian \
     european europeans asiatic austrian austrians prussian prussians hungarian bohemian swiss \
     belgian portuguese hindu hindoo hindoos mussulman moslem moslems mohammedan mahometan \
     egyptian egyptians trojan trojans norman normans saxon saxons celtic gaelic briton \
     britons british parisian parisians londoner venetian florentine \
     iroquois mohawk mohawks sioux apache apaches comanche comanches cherokee creole kaffir \
     christian christians christianity catholic catholics catholicism protestant protestants \
     puritan puritans quaker quakers jesuit jesuits methodist baptist presbyterian anglican \
     lutheran calvinist papist whig whigs tory tories radical radicals conservative liberal \
     liberals republican republicans democrat democrats royalist royalists socialist \
     socialists bolshevik federal confederate union yankee yankees \
     shakespeare shakspeare homer virgil dante milton byron goethe schiller horace ovid plato \
     socrates aristotle cicero plutarch hamlet macbeth romeo juliet othello lear falstaff \
     spenser chaucer dryden shelley keats wordsworth tennyson voltaire rousseau moliere \
     racine corneille raphael titian rembrandt beethoven mozart wagner handel chopin bach \
     napoleonic elizabethan georgian victorian gothic \
     government parliament congress majesty highness excellency lordship ladyship honour honor \
     worship grace reverence eminence holiness sire state church bank mass \
     north south east west northern southern eastern western \
     bastille louvre tuileries sorbonne vatican capitol colosseum pantheon kremlin \
     chapter book part volume act scene letter note finis \
     mamma papa mama mammy daddy dad mum mother father granny grandmamma grandpapa grandpa \
     grandma auntie aunty nurse nursey baby cook doctor captain colonel madam madame sir miss \
     monsieur signor signora signorina senor senora master mistress squire parson \
     majesty's mon ma mein herr frau dieu ciel bon oui non parbleu diable";

const FAME: &str = "addison pope dryden swift johnson boswell goldsmith fielding richardson \
     smollett scott byron shelley cowper carlyle ruskin macaulay emerson thackeray dickens \
     tennyson browning darwin huxley locke hume bacon gibbon newton burke pitt fox nelson \
     wellington washington lincoln cromwell luther calvin napoleon bonaparte buonaparte \
     caesar c\u{e6}sar zola hugo balzac moli\u{e8}re moliere milton shakespeare";

const PLAIN: &str =
    "a about above after again against ah alas all almost already also although always am \
     among an and another any anyhow anything are as at away aye back be because before \
     behind below beneath beside besides between beyond both but by bye can cannot certainly \
     come could damn dear did do does don't down during each eh either else enough even ever \
     every everybody everyone everything except farewell few first five for four from get \
     give go good goodbye good-bye good-night half halloo hallo hark have he hello hence her \
     here hers herself hey hi him himself his ho how however hullo hum hurrah hush i if in \
     indeed instead into is it its itself just last less let like listen little long look ma'am \
     many maybe me meanwhile might mine more moreover most much must my myself nay \
     nearly neither never nevertheless next no nobody none nonsense nor not nothing now o of \
     off often oh old on once one only or other others otherwise ought our ourselves out over \
     own pardon people perhaps please poor pray presently pshaw quick quite rather really \
     right said say second see seven shall she should since six so some somebody someone \
     something sometimes soon still stop such sure ten thank thanks that the thee their \
     theirs them themselves then there therefore these they thine think third this those thou \
     though three through thus thy till to to-day to-morrow to-night tomorrow tonight too \
     truly turn twenty two under unless until up upon us very wait was we welcome well were \
     what whatever when whenever where whether which while who whoever whom whose why will \
     with within without won't would yea yes yesterday yet you young your yours yourself \
     whereupon having being seeing hearing looking taking coming going even though although \
     tut bah pooh pah ha ha-ha humph hem mr mrs messrs mesdames gentlemen ladies sirs \
     nowhere everywhere somewhere anywhere hither thither whence whither lo behold amen adieu \
     bravo encore ay ye zounds egad gad begad faith lest amid beyond toward towards along \
     across around great big black white red blue green holy high new number";

/// How a title is used.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Title {
    /// 'm', 'f', or '-' for either.
    pub gender: char,
    /// Goes before a family's name, as Mr. does, or a person's own, as Sir.
    pub family: bool,
    /// A person cannot well have two of these: a general is not a captain.
    pub rank: bool,
    /// Taken from a husband.
    pub wife: bool,
    /// Can be followed by "of" and a place.
    pub of: bool,
}

#[allow(clippy::fn_params_excessive_bools)]
const fn title(gender: char, family: bool, rank: bool, wife: bool, of: bool) -> Title {
    Title {
        gender,
        family,
        rank,
        wife,
        of,
    }
}

const MISTER: Title = title('m', true, false, false, false);
const RANK: Title = title('m', true, true, false, false);
const OWN_MAN: Title = title('m', false, false, false, false);
const OWN_WOMAN: Title = title('f', false, false, false, false);
const PEER: Title = title('m', true, true, false, true);
const PEERESS: Title = title('f', true, true, true, true);
const RULER: Title = title('m', false, true, false, true);
const RULER_WOMAN: Title = title('f', false, true, false, true);

/// Titles, in small letters and without a stop.
pub const TITLES: [(&str, Title); 105] = [
    ("mr", MISTER),
    ("mister", MISTER),
    ("monsieur", MISTER),
    ("m", MISTER),
    ("herr", MISTER),
    ("signor", MISTER),
    ("se\u{f1}or", MISTER),
    ("senor", MISTER),
    ("mynheer", MISTER),
    ("maitre", MISTER),
    ("ma\u{ee}tre", MISTER),
    ("squire", MISTER),
    ("sahib", MISTER),
    ("mrs", title('f', true, false, true, false)),
    ("madame", title('f', true, false, true, false)),
    ("mme", title('f', true, false, true, false)),
    ("madam", title('f', true, false, true, false)),
    ("frau", title('f', true, false, true, false)),
    ("signora", title('f', true, false, true, false)),
    ("se\u{f1}ora", title('f', true, false, true, false)),
    ("widow", title('f', true, false, true, false)),
    ("dame", title('f', true, false, true, false)),
    ("goody", title('f', true, false, true, false)),
    ("miss", title('f', true, false, false, false)),
    ("mademoiselle", title('f', true, false, false, false)),
    ("mlle", title('f', true, false, false, false)),
    ("fr\u{e4}ulein", title('f', true, false, false, false)),
    ("fraulein", title('f', true, false, false, false)),
    ("signorina", title('f', true, false, false, false)),
    ("captain", RANK),
    ("capt", RANK),
    ("cap'n", RANK),
    ("colonel", RANK),
    ("col", RANK),
    ("major", RANK),
    ("general", RANK),
    ("gen", RANK),
    ("lieutenant", RANK),
    ("lieut", RANK),
    ("sergeant", RANK),
    ("serjeant", RANK),
    ("sergt", RANK),
    ("corporal", RANK),
    ("admiral", RANK),
    ("commodore", RANK),
    ("commander", RANK),
    ("ensign", RANK),
    ("commandant", RANK),
    ("inspector", RANK),
    ("superintendent", RANK),
    ("constable", RANK),
    ("sheriff", RANK),
    ("judge", RANK),
    ("justice", RANK),
    ("governor", RANK),
    ("senator", RANK),
    ("president", RANK),
    ("alderman", RANK),
    ("deacon", RANK),
    ("parson", RANK),
    ("reverend", RANK),
    ("rev", RANK),
    ("bishop", PEER),
    ("archbishop", PEER),
    ("cardinal", RANK),
    ("abb\u{e9}", RANK),
    ("abbe", RANK),
    ("cur\u{e9}", RANK),
    ("canon", RANK),
    ("dean", RANK),
    ("doctor", RANK),
    ("dr", RANK),
    ("professor", RANK),
    ("lord", PEER),
    ("baron", PEER),
    ("count", PEER),
    ("comte", PEER),
    ("marquis", PEER),
    ("marquess", PEER),
    ("viscount", PEER),
    ("vicomte", PEER),
    ("chevalier", PEER),
    ("earl", PEER),
    ("duke", PEER),
    ("duc", PEER),
    ("lady", title('f', true, true, true, false)),
    ("baroness", PEERESS),
    ("countess", PEERESS),
    ("marchioness", PEERESS),
    ("marquise", PEERESS),
    ("duchess", PEERESS),
    ("sir", title('m', false, true, false, false)),
    ("master", OWN_MAN),
    ("mas'r", OWN_MAN),
    ("massa", OWN_MAN),
    ("marse", OWN_MAN),
    ("marster", OWN_MAN),
    ("don", OWN_MAN),
    ("prince", RULER),
    ("king", RULER),
    ("emperor", RULER),
    ("princess", RULER_WOMAN),
    ("queen", RULER_WOMAN),
    ("empress", RULER_WOMAN),
    ("infanta", RULER_WOMAN),
];

/// Kings and queens a year is told by.
pub const REIGNS: [&str; 23] = [
    "john",
    "george",
    "charles",
    "james",
    "henry",
    "william",
    "edward",
    "richard",
    "victoria",
    "anne",
    "elizabeth",
    "bess",
    "mary",
    "louis",
    "philip",
    "arthur",
    "alfred",
    "lear",
    "david",
    "solomon",
    "charlotte",
    "napoleon",
    "herod",
];

/// Kin and religious titles, which are often used with no name after them.
pub const HOUSEHOLD: [(&str, Title); 12] = [
    ("aunt", OWN_WOMAN),
    ("auntie", OWN_WOMAN),
    ("aunty", OWN_WOMAN),
    ("uncle", OWN_MAN),
    ("cousin", title('-', false, false, false, false)),
    ("father", OWN_MAN),
    ("brother", OWN_MAN),
    ("sister", OWN_WOMAN),
    ("mother", OWN_WOMAN),
    ("granny", OWN_WOMAN),
    ("grandfather", OWN_MAN),
    ("nurse", OWN_WOMAN),
];

/// Short words inside a name: de, von, of the.
pub const PARTICLES: [&str; 16] = [
    "de", "du", "des", "la", "le", "les", "von", "van", "der", "den", "di", "da", "del", "della",
    "ten", "ter",
];

/// After a name and no part of it.
pub const AFTER_NAME: [&str; 7] = ["esq", "esquire", "jr", "junior", "sr", "senior", "bart"];

/// What somebody is rather than who, where a title does not say so already.
pub const OFFICES: [&str; 61] = [
    "missis",
    "missus",
    "sire",
    "monseigneur",
    "maire",
    "mayor",
    "prosecutor",
    "superior",
    "speaker",
    "chairman",
    "librarian",
    "highness",
    "majesty",
    "excellency",
    "regent",
    "pr\u{e9}sident",
    "procureur",
    "ambassador",
    "minister",
    "secretary",
    "treasurer",
    "coroner",
    "chancellor",
    "commissioner",
    "confessor",
    "abbess",
    "prioress",
    "abbot",
    "prior",
    "principal",
    "director",
    "editor",
    "author",
    "stranger",
    "magistrate",
    "chief",
    "marshal",
    "commissary",
    "notary",
    "clerk",
    "attorney",
    "counsel",
    "lordship",
    "ladyship",
    "baronet",
    "vicar",
    "rector",
    "esquire",
    "tsar",
    "czar",
    "pa",
    "ma",
    "papa",
    "mamma",
    "mama",
    "empereur",
    "curate",
    "parson",
    "squire",
    "constable",
    "beadle",
];

/// Short and pet forms, each with the name it is short for.
pub const PET: [(&str, &str); 68] = [
    ("abby", "abigail"),
    ("aggie", "agnes"),
    ("alec", "alexander"),
    ("alick", "alexander"),
    ("andy", "andrew"),
    ("annie", "anne"),
    ("archie", "archibald"),
    ("art", "arthur"),
    ("bab", "barbara"),
    ("becky", "rebecca"),
    ("ben", "benjamin"),
    ("bertie", "albert"),
    ("bess", "elizabeth"),
    ("bessie", "elizabeth"),
    ("bessy", "elizabeth"),
    ("beth", "elizabeth"),
    ("betsey", "elizabeth"),
    ("betsy", "elizabeth"),
    ("betty", "elizabeth"),
    ("bill", "william"),
    ("billy", "william"),
    ("bob", "robert"),
    ("carrie", "caroline"),
    ("charley", "charles"),
    ("charlie", "charles"),
    ("dan", "daniel"),
    ("davy", "david"),
    ("dick", "richard"),
    ("dolly", "dorothy"),
    ("eliza", "elizabeth"),
    ("emmy", "emily"),
    ("fanny", "frances"),
    ("frank", "francis"),
    ("fred", "frederick"),
    ("freddy", "frederick"),
    ("georgy", "george"),
    ("harry", "henry"),
    ("jack", "john"),
    ("jem", "james"),
    ("jenny", "jane"),
    ("jim", "james"),
    ("jimmy", "james"),
    ("joe", "joseph"),
    ("johnny", "john"),
    ("kate", "catherine"),
    ("kitty", "catherine"),
    ("larry", "lawrence"),
    ("lizzie", "elizabeth"),
    ("lizzy", "elizabeth"),
    ("maggie", "margaret"),
    ("mat", "matthew"),
    ("matty", "matilda"),
    ("maudie", "maud"),
    ("mike", "michael"),
    ("molly", "mary"),
    ("nat", "nathaniel"),
    ("ned", "edward"),
    ("nell", "ellen"),
    ("nelly", "ellen"),
    ("peggy", "margaret"),
    ("phil", "philip"),
    ("rosy", "rosamond"),
    ("sam", "samuel"),
    ("susy", "susan"),
    ("ted", "edward"),
    ("tom", "thomas"),
    ("tommy", "thomas"),
    ("will", "william"),
];

/// Pet forms that are often a name of their own.
pub const OWN_PET: &str =
    "jack harry betty betsy betsey bessy bessie bess molly jenny will ben kitty \
                           fanny frank dolly becky nelly bill georgy";

/// Everyday given names whose gender is not in doubt, for telling a son from
/// a daughter of one family. A name that is not here is judged by the he or
/// she that follows it.
pub const MEN: &str =
    "adam albert alexander alfred andrew anthony archibald arthur augustus benjamin bernard \
     charles christopher daniel david dennis edgar edmund edward edwin ernest eugene felix \
     francis franz frederick geoffrey george gerald gilbert godfrey gregory guy harold henry \
     herbert horace hubert hugh ivan jacob james jacques jean jeremiah john jonathan joseph \
     joshua karl lawrence leonard lewis louis luke mark martin matthew maurice michael \
     nathaniel nicholas oliver oscar owen patrick paul peter philip ralph reginald richard \
     robert roger roland rupert samuel sebastian sidney silas simon stephen theodore thomas \
     timothy toby tobias victor vincent walter wilfred william tom dick harry jack jim joe \
     bob bill ned sam ben dan fred frank will charley charlie johnny jimmy tommy billy \
     pierre andr\u{e9} andre henri fran\u{e7}ois antoine philippe armand gaston hans fritz otto \
     wilhelm heinrich pedro juan antonio carlos giovanni giuseppe alexey dmitri sergey pavel \
     nikolay nikolai nicolas kolya mikhail mihail misha fyodor feodor grigory ivan ilya petya pyotr \
     rodion stepan vassily vasili vladimir boris anatole hippolyte porfiry semyon osip yakov \
     andrey maxim lev kuzma afanasy arkady yevgeny ignat vanya mitya alyosha alphonse auguste \
     baptiste claude emile \u{e9}mile etienne \u{e9}tienne georges gustave jules julien laurent \
     leon l\u{e9}on lucien marcel philibert raoul rene ren\u{e9} theophile yves alonzo angelo \
     carlo diego enrico filippo francesco juan luigi manuel miguel pablo paolo pietro ramon \
     abel abner abraham abram alan alec alick allan ambrose amos angus arnold aubrey barnaby \
     basil bertie bertram bevis caleb cecil clarence clement clifford cuthbert cyril denis \
     donald douglas duncan ebenezer eben elijah enoch ephraim evan ezra ferdinand gabriel \
     giles godfrey hector herman hiram horatio humphrey ichabod ike isaac jabez jake jasper \
     jeffrey jem jerome jerry jesse job joel jonah jonas josiah jude julian justin kenneth \
     lancelot larry launcelot leopold levi lionel lucius marmaduke matt mike miles mortimer \
     moses murdoch nat nathan neil neville nick noah norman obadiah orlando patsy percival \
     percy phil phineas pip ranulph ralph rick robin roderick rodney roderic rory rufus \
     salvator sandy septimus seth sigismund simeon solomon stanley steve sydney ted teddy \
     terence theobald tim titus tristram ulysses uriah valentine vernon vivian wat wilfrid \
     willie zachary";
pub const WOMEN: &str =
    "ada adela adelaide agatha agnes alice amelia amy anna anne annie arabella augusta \
     barbara beatrice bella bertha betsy betty blanche bridget caroline catherine cecilia \
     celia charlotte clara clarissa constance cornelia deborah diana dinah dora dorothea \
     dorothy edith eleanor eliza elizabeth ellen elsie emily emma esther ethel eva evelyn \
     fanny flora florence frances georgiana gertrude gwendolen hannah harriet helen \
     helena henrietta hester hilda honora ida isabel isabella jane janet jenny jessie \
     joan josephine judith julia juliet kate katharine katherine kathleen kitty laura \
     lavinia letitia lily lizzie lizzy louisa louise lucilla lucy lydia mabel madeleine \
     maggie margaret maria marian marianne marie martha mary matilda maud mildred millicent \
     minnie molly nancy nell nelly olivia ophelia patience patty peggy penelope philippa \
     phoebe phyllis polly priscilla rachel rebecca rosa rosalind rosamond rose ruth sally \
     sarah selina sophia sophy susan susanna sylvia theresa ursula violet virginia winifred \
     natasha sonia sonya katerina varvara marya h\u{e9}l\u{e8}ne eug\u{e9}nie juliette \
     agafya aglaya alexandra alyona amalia anastasia anisya avdotya darya dunya ekaterina \
     fenya grusha grushenka katya kitty lizaveta liza masha matryona nadya nastasya natalya \
     nastenka olga pelageya polina praskovya pulcheria sofya sonechka tatiana tatyana varenka \
     vera yelena yulia zina adele ad\u{e8}le aim\u{e9}e am\u{e9}lie annette antoinette \
     babette blanchette camille cecile c\u{e9}cile claire clemence cl\u{e9}mence clotilde \
     cosette denise desiree d\u{e9}sir\u{e9}e elise \u{e9}lise emilie \u{e9}milie estelle fantine \
     fran\u{e7}oise genevieve genevi\u{e8}ve germaine hermine hortense jeanne jeannette lisette \
     lucie madelon margot marguerite marianna mathilde nanon ninon rosalie rosette suzanne \
     therese th\u{e9}r\u{e8}se val\u{e9}rie valerie virginie yvonne beatriz bianca carlotta \
     dolores francesca gemma giulia inez isabelle lucia manuela mercedes paquita pilar teresa \
     abigail adelina ailsa aileen alicia aline alison allegra althea amanda angela angelica \
     angelina annabel annabella annis anthea aurora avis belinda belle berenice bess bessie \
     betsey bettina biddy bridget candace carmen carrie cassandra cassy cherry christiana \
     christina christine cicely cissy claudia clementina cora coralie corinna daisy daphne \
     delia della dolly dorcas doris drusilla edna edwina effie elaine eleanora elena elfrida \
     elinor elisabeth ella ellie elsa elspeth elvira emmeline enid ermine erminia esmeralda \
     estella eudora eugenia eulalia eunice euphemia eustacia evangeline evelina eveline \
     fidelia flossie freda georgy georgina geraldine gladys gracie greta griselda gwen \
     gwendoline hagar hatty helene henriette hepzibah hetty hilary hildegarde honor hope \
     imogen ione irene iris isobel ivy jemima jean jenny jerusha jess jessica jo joanna \
     josepha joyce juliana kate keziah lena leonora leslie lettice letty lilian lilias \
     lillian linda lois lola loretta lorna lottie lou lucretia lucinda lydia madge magdalen \
     magdalena maisie mamie marcella marcia margery marianna marietta marigold marion \
     marjorie maudie mavis meg mehitable melissa mercy meta mina minna miranda miriam \
     mollie mona monica muriel myra myrtle nan nannie naomi nellie nettie netta nina nora \
     norah olive olivia pamela pansy patricia pauline pen penny perdita phemie phoebe \
     pollie portia prudence psyche queenie rhoda rosabel rosamund rosanna rosetta rosie \
     rosina rosy rowena roxana ruby sabina sadie sal salome sara sibyl sophie stella sue \
     susannah sybil tabitha tess tessa theodora thomasin tilly tina trixie una unity vesta \
     victoria viola vivien wilhelmina winnie yolande zoe zuleika";
