//! Model queries that the compiler checks: joins, selections, groups, and subqueries.

use crate::support::on_each_database;
use laravel::config::database::ConnectionConfig;
use laravel::db::{self, Driver, Predicate, col};
use laravel::model::{self, HasMany, Relation, create, model, view};
use laravel::testing::prelude::*;

#[model]
pub struct Author {
    pub id: i64,
    pub name: String,
    pub country: Option<String>,
    #[has_many]
    pub books: HasMany<Book>,
}

#[model]
pub struct Book {
    pub id: i64,
    pub author_id: i64,
    pub title: String,
    pub pages: i64,
    pub published: bool,
    #[has_many]
    pub reviews: HasMany<Review>,
}

#[model]
pub struct Review {
    pub id: i64,
    pub book_id: i64,
    pub stars: i64,
}

model::alias!(pub Longer = Book);

#[derive(Debug, PartialEq, db::FromRow)]
struct Shelved {
    title: String,
    author: Option<String>,
}

#[derive(Debug, PartialEq, db::FromRow)]
struct Kind {
    r#type: String,
}

/// The books of one author, as the rows of a grouped query.
#[view]
#[derive(Debug, PartialEq)]
pub struct Shelf {
    pub author_id: i64,
    pub pages: Option<i64>,
    pub books: u64,
}

#[view]
#[derive(Debug, PartialEq)]
pub struct Ranked {
    pub title: String,
    pub position: u64,
}

#[view]
#[derive(Debug, PartialEq)]
pub struct Chain {
    pub id: i64,
    pub depth: i64,
}

impl Book {
    /// A scope, which a query of `Book` or a query that joins it accepts.
    fn long() -> Predicate<Book> {
        Book::pages.ge(300)
    }
}

fn app(connection: ConnectionConfig) -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_config(move |config, _| {
            config.database.default = "app".into();
            config.database.add_connection("app", connection);
        })
        .create()
}

async fn library() -> laravel::Result<()> {
    let connection = db::default_connection()?;
    connection
        .schema()
        .create("authors", |table| {
            table.id();
            table.string("name");
            table.string("country").nullable();
        })
        .await?;
    connection
        .schema()
        .create("books", |table| {
            table.id();
            table.big_integer("author_id");
            table.string("title");
            table.big_integer("pages");
            table.boolean("published");
        })
        .await?;
    connection
        .schema()
        .create("reviews", |table| {
            table.id();
            table.big_integer("book_id");
            table.big_integer("stars");
        })
        .await?;

    let ursula = create!(Author {
        name: "Ursula",
        country: Some("US".to_owned())
    })
    .await?;
    let stanislaw = create!(Author {
        name: "Stanislaw",
        country: Some("PL".to_owned())
    })
    .await?;
    create!(Author { name: "Nobody" }).await?;
    let books = [
        (&ursula, "The Dispossessed", 387, true),
        (&ursula, "The Lathe of Heaven", 184, true),
        (&ursula, "Draft", 20, false),
        (&stanislaw, "Solaris", 204, true),
    ];
    for (author, title, pages, published) in books {
        let book = create!(Book {
            author_id: author.id,
            title,
            pages,
            published
        })
        .await?;
        if published {
            create!(Review {
                book_id: book.id,
                stars: 5
            })
            .await?;
        }
        if pages > 300 {
            create!(Review {
                book_id: book.id,
                stars: 3
            })
            .await?;
        }
    }

    Ok(())
}

/// A selection gives the rows its own types, and a query still filters and orders after it.
async fn a_selection_types_the_rows(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;

        let titles: Vec<String> = Book::query().select(Book::title).order_by(Book::id).get().await?;
        assert_eq!(titles, ["The Dispossessed", "The Lathe of Heaven", "Draft", "Solaris"]);

        let long: Vec<(String, i64)> = Book::query()
            .select((Book::title, Book::pages))
            .filter(Book::long())
            .get()
            .await?;
        assert_eq!(long, [("The Dispossessed".to_owned(), 387)]);

        let doubled: Vec<(i64, i64)> = Book::query()
            .filter(Book::published.eq(false))
            .select((Book::id, Book::pages * 2))
            .get()
            .await?;
        assert_eq!(doubled, [(3, 40)]);

        // A remainder is an `Option`, because some databases answer a remainder by zero with NULL.
        let odd: Vec<Option<i64>> = Book::query()
            .filter(Book::id.eq(1))
            .select(Book::pages % 2)
            .get()
            .await?;
        assert_eq!(odd, [Some(1)]);

        // Arithmetic combines numbers of one type, which `read_as` gives the other operand.
        let weighted: Vec<f64> = Book::query()
            .filter(Book::id.eq(3))
            .select(Book::pages.read_as::<f64>() * 1.5)
            .get()
            .await?;
        assert_eq!(weighted, [30.0]);

        // A sum is NULL when no row has a value, and `read_as` keeps it an `Option`.
        let halves: Vec<(i64, Option<f64>)> = Book::query()
            .group_by(Book::author_id)
            .select((Book::author_id, Book::pages.sum().read_as::<f64>() * 0.5))
            .order_by(Book::author_id)
            .get()
            .await?;
        assert_eq!(halves, [(1, Some(295.5)), (2, Some(102.0))]);

        let authors = Book::query().select(Book::author_id).distinct().count().await?;
        assert_eq!(authors, 2);

        let first: Option<(String, Option<String>)> = Author::query()
            .select((Author::name, Author::country))
            .order_by(Author::name.desc())
            .first()
            .await?;
        assert_eq!(first, Some(("Ursula".to_owned(), Some("US".to_owned()))));

        Ok(())
    })
    .await
}

/// A join on a model's query lets the query read that model, and a `left_join` makes what it
/// reads an `Option`.
async fn a_join_adds_a_model_to_the_query(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;

        let polish: Vec<Book> = Book::query()
            .join(Author::query(), Book::author_id.eq(Author::id))
            .filter(Author::country.eq("PL"))
            .get()
            .await?;
        assert_eq!(
            polish.iter().map(|book| book.title.as_str()).collect::<Vec<_>>(),
            ["Solaris"]
        );

        let pairs: Vec<(String, String)> = Book::query()
            .join(
                Author::query(),
                Book::author_id.eq(Author::id) & Book::published.eq(true),
            )
            .filter(Book::long())
            .select((Author::name, Book::title))
            .get()
            .await?;
        assert_eq!(pairs, [("Ursula".to_owned(), "The Dispossessed".to_owned())]);

        let with_books: Vec<(String, Option<String>)> = Author::query()
            .left_join(Book::query(), Book::author_id.eq(Author::id) & Book::pages.gt(200))
            .select((Author::name, Book::title))
            .order_by(Author::id)
            .order_by(Book::id)
            .get()
            .await?;
        assert_eq!(
            with_books,
            [
                ("Ursula".to_owned(), Some("The Dispossessed".to_owned())),
                ("Stanislaw".to_owned(), Some("Solaris".to_owned())),
                ("Nobody".to_owned(), None),
            ]
        );

        // A joined query with clauses of its own joins as a derived table.
        let published = Book::query().filter(Book::published.eq(true));
        let counts: Vec<(String, u64)> = Author::query()
            .join(published, Book::author_id.eq(Author::id))
            .group_by(Author::id)
            .select((Author::name, Book::id.count()))
            .order_by(Author::id)
            .get()
            .await?;
        assert_eq!(counts, [("Ursula".to_owned(), 2), ("Stanislaw".to_owned(), 1)]);

        Ok(())
    })
    .await
}

/// A grouped query reads its grouped columns and aggregates, in `select`, `having`, and `order_by`.
async fn a_grouped_query_reads_groups_and_aggregates(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;

        let pages: Vec<(i64, Option<i64>, u64)> = Book::query()
            .group_by(Book::author_id)
            .select((Book::author_id, Book::pages.sum(), db::count()))
            .order_by(Book::author_id)
            .get()
            .await?;
        assert_eq!(pages, [(1, Some(591), 3), (2, Some(204), 1)]);

        // Columns named at run time group a query too, which then reads aggregates.
        let named: Vec<u64> = Book::query()
            .group_by(vec![String::from("author_id")])
            .select(db::count())
            .order_by("author_id")
            .get()
            .await?;
        assert_eq!(named, [3, 1]);

        // The selection may come first, and the groups keep an earlier ordering.
        let longest: Vec<(i64, Option<i64>)> = Book::query()
            .order_by(Book::author_id.desc())
            .select((Book::author_id, Book::pages.max()))
            .group_by(Book::author_id)
            .get()
            .await?;
        assert_eq!(longest, [(2, Some(204)), (1, Some(387))]);

        // Grouping by a joined model's key reads its columns. A condition on that model goes in
        // the join, because PostgreSQL sees no key through the subquery of a filtered query.
        let american: Vec<(String, u64)> = Book::query()
            .join(
                Author::query(),
                Book::author_id.eq(Author::id) & Author::country.eq("US"),
            )
            .group_by(Author::id)
            .select((Author::name, db::count()))
            .get()
            .await?;
        assert_eq!(american, [("Ursula".to_owned(), 3)]);

        let busy: Vec<(i64, Option<i64>)> = Book::query()
            .select((Book::author_id, Book::pages.max()))
            .group_by(Book::author_id)
            .having(db::count().gt(1))
            .get()
            .await?;
        assert_eq!(busy, [(1, Some(387))]);

        let by_stars: Vec<(String, Option<f64>)> = Book::query()
            .join(Review::query(), Review::book_id.eq(Book::id))
            .group_by(Book::id)
            .select((Book::title, Review::stars.avg()))
            .having(Review::stars.avg().lt(5.0))
            .order_by(Review::stars.avg().desc())
            .get()
            .await?;
        assert_eq!(by_stars, [("The Dispossessed".to_owned(), Some(4.0))]);

        let by_two: Vec<(i64, bool, u64)> = Book::query()
            .group_by((Book::author_id, Book::published))
            .select((Book::author_id, Book::published, Book::id.count()))
            .order_by(Book::author_id)
            .order_by(Book::published)
            .get()
            .await?;
        assert_eq!(by_two, [(1, false, 1), (1, true, 2), (2, true, 1)]);

        // Aggregates alone make one row, whatever the query ordered by.
        let totals: (u64, Option<i64>, Option<i64>) = Book::query()
            .order_by(Book::title)
            .select((db::count(), Book::pages.min(), Book::pages.max()))
            .sole()
            .await?;
        assert_eq!(totals, (4, Some(20), Some(387)));

        // Grouping by the key keeps the query returning models.
        let reviewed: Vec<Book> = Book::query()
            .join(Review::query(), Review::book_id.eq(Book::id))
            .group_by(Book::id)
            .having(Review::id.count().ge(2))
            .get()
            .await?;
        assert_eq!(reviewed.len(), 1);
        assert_eq!(reviewed[0].title, "The Dispossessed");

        Ok(())
    })
    .await
}

/// A model query that selects one value is a subquery of that value's type.
async fn a_selection_is_a_typed_subquery(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let names = |condition: Predicate<Author>| {
            Author::query()
                .filter(condition)
                .order_by(Author::id)
                .pluck(Author::name)
        };

        let published = Book::query().filter(Book::published.eq(true)).select(Book::author_id);
        assert_eq!(
            names(Author::id.is_in(published.clone())).await?,
            ["Ursula", "Stanislaw"]
        );
        assert_eq!(names(Author::id.is_not_in(published)).await?, ["Nobody"]);

        let longest = Book::query().select(Book::pages.max());
        let titles: Vec<String> = Book::query()
            .filter(Book::pages.eq(longest))
            .select(Book::title)
            .get()
            .await?;
        assert_eq!(titles, ["The Dispossessed"]);

        // Two selections of the same row type make a union, whichever models they read.
        let names: Vec<String> = Author::query()
            .filter(Author::country.eq("PL"))
            .select(Author::name)
            .union(Book::query().filter(Book::long()).select(Book::title))
            .order_by("name")
            .get()
            .await?;
        assert_eq!(names, ["Stanislaw", "The Dispossessed"]);
        let twice = Book::query()
            .select(Book::author_id)
            .union_all(Book::query().select(Book::author_id))
            .into_table_query()
            .count()
            .await?;
        assert_eq!(twice, 8);

        let average = Book::query().select(Book::pages.avg()).scalar();
        let above: Vec<String> = Book::query()
            .filter(Book::pages.expr().gt(average))
            .select(Book::title)
            .order_by(Book::id)
            .get()
            .await?;
        assert_eq!(above, ["The Dispossessed", "Solaris"]);

        Ok(())
    })
    .await
}

/// Conditions on one model share a type, so a list, a `match`, or an `Option` holds them.
async fn conditions_on_a_model_compose_at_run_time(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let titles = |condition: Predicate<Book>| Book::query().filter(condition).order_by(Book::id).pluck(Book::title);

        let filters = [Some("published"), None, Some("long")];
        let conditions = filters.map(|filter| {
            filter.map(|filter| match filter {
                "published" => Book::published.eq(true),
                "long" => Book::long() | Book::title.starts_with("Sol"),
                _ => !Book::title.is_in(["Draft"]),
            })
        });
        assert_eq!(titles(db::all(conditions)).await?, ["The Dispossessed", "Solaris"]);
        assert_eq!(
            titles(db::any([Book::pages.lt(100), Book::pages.between(200, 300)])).await?,
            ["Draft", "Solaris"]
        );

        let search: Option<&str> = Some("Heaven");
        let sort = "pages";
        let found: Vec<String> = Book::query()
            .filter(search.map(|search| Book::title.contains(search)))
            .when(sort == "pages", |books| books.order_by(Book::pages.desc()))
            .order_by(match sort {
                "title" => Book::title.asc(),
                _ => Book::id.desc(),
            })
            .pluck(Book::title)
            .await?;
        assert_eq!(found, ["The Lathe of Heaven"]);

        // Conditions on two models join with `and`, and the joined query accepts them.
        let both = Book::published.eq(true).and(Author::country.eq("US"));
        let count = Book::query()
            .join(Author::query(), Book::author_id.eq(Author::id))
            .filter(both)
            .count()
            .await?;
        assert_eq!(count, 2);

        Ok(())
    })
    .await
}

/// A correlated subquery names the outer model it reads, and then filters a query of that model.
async fn a_subquery_reads_the_query_around_it(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let names = |condition: Predicate<Author>| {
            Author::query()
                .filter(condition)
                .order_by(Author::id)
                .pluck(Author::name)
        };

        let long_books = Book::query()
            .correlated::<Author>()
            .filter(Book::author_id.eq(Author::id) & Book::long());
        assert_eq!(names(db::exists(long_books.clone())).await?, ["Ursula"]);
        assert_eq!(names(!db::exists(long_books)).await?, ["Stanislaw", "Nobody"]);

        let pages = Book::query()
            .correlated::<Author>()
            .filter(Book::author_id.eq(Author::id))
            .select(Book::pages.sum())
            .scalar();
        let totals: Vec<(String, Option<i64>)> = Author::query()
            .select((Author::name, pages.clone()))
            .order_by(Author::id)
            .get()
            .await?;
        assert_eq!(
            totals,
            [
                ("Ursula".to_owned(), Some(591)),
                ("Stanislaw".to_owned(), Some(204)),
                ("Nobody".to_owned(), None),
            ]
        );
        assert_eq!(names(pages.gt(500)).await?, ["Ursula"]);

        Ok(())
    })
    .await
}

/// A relation's condition is a condition on the model that has the relation, and what it asks
/// of the related rows is a condition on the related model.
async fn a_relation_is_a_condition_on_its_model(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let names = |condition: Predicate<Author>| {
            Author::query()
                .filter(condition)
                .order_by(Author::id)
                .pluck(Author::name)
        };

        assert_eq!(names(Author::books.exists_where(Book::long())).await?, ["Ursula"]);
        assert_eq!(
            names(Author::books.count().ge(2) | Author::name.eq("Nobody")).await?,
            ["Ursula", "Nobody"]
        );
        assert_eq!(
            names(Author::books.count_where(Book::published.eq(true)).eq(1)).await?,
            ["Stanislaw"]
        );

        let reviewed_short: Vec<String> = Author::query()
            .has_where(Author::books, Book::reviews.exists() & Book::pages.lt(200))
            .pluck(Author::name)
            .await?;
        assert_eq!(reviewed_short, ["Ursula"]);

        let by_books: Vec<String> = Author::query()
            .order_by(Author::books.count().desc())
            .order_by(Author::id)
            .pluck(Author::name)
            .await?;
        assert_eq!(by_books, ["Ursula", "Stanislaw", "Nobody"]);

        // A joined query accepts the relation of the model it joins.
        let reviewed: Vec<String> = Author::query()
            .join(Book::query(), Book::author_id.eq(Author::id))
            .filter(Book::reviews.count().ge(2))
            .pluck(Author::name)
            .await?;
        assert_eq!(reviewed, ["Ursula"]);

        Ok(())
    })
    .await
}

/// A `right_join` keeps every row of the joined model, so the query reads its own model as an
/// `Option` from then on.
async fn a_right_join_makes_the_earlier_tables_optional(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;

        let titles: Vec<(String, Option<String>)> = Book::query()
            .right_join(Author::query(), Book::author_id.eq(Author::id))
            .filter(Author::name.ne("Ursula"))
            .select((Author::name, Book::title))
            .order_by(Author::id)
            .get()
            .await?;
        assert_eq!(
            titles,
            [
                ("Stanislaw".to_owned(), Some("Solaris".to_owned())),
                ("Nobody".to_owned(), None),
            ]
        );

        let counts: Vec<(String, u64)> = Book::query()
            .right_join(Author::query(), Book::author_id.eq(Author::id))
            .group_by(Author::id)
            .select((Author::name, Book::id.count()))
            .order_by(Author::id.expr().asc())
            .get()
            .await?;
        assert_eq!(
            counts,
            [
                ("Ursula".to_owned(), 3),
                ("Stanislaw".to_owned(), 1),
                ("Nobody".to_owned(), 0)
            ]
        );

        Ok(())
    })
    .await
}

/// An alias names a model's table a second time, so a query joins the table with itself and a
/// subquery reads the table of the query around it.
async fn an_alias_reads_a_table_twice(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let longer_by_the_author =
            || Longer::col(Book::author_id).eq(Book::author_id) & Longer::col(Book::pages).gt(Book::pages);

        let pairs: Vec<(String, Option<String>)> = Book::query()
            .left_join(Longer::query(), longer_by_the_author())
            .select((Book::title, Longer::col(Book::title)))
            .order_by(Book::id)
            .order_by(Longer::col(Book::id))
            .get()
            .await?;
        let pair = |title: &str, longer: Option<&str>| (title.to_owned(), longer.map(str::to_owned));
        assert_eq!(
            pairs,
            [
                pair("The Dispossessed", None),
                pair("The Lathe of Heaven", Some("The Dispossessed")),
                pair("Draft", Some("The Dispossessed")),
                pair("Draft", Some("The Lathe of Heaven")),
                pair("Solaris", None),
            ]
        );

        let longest: Vec<String> = Book::query()
            .filter(!db::exists(
                Longer::query().correlated::<Book>().filter(longer_by_the_author()),
            ))
            .order_by(Book::id)
            .pluck(Book::title)
            .await?;
        assert_eq!(longest, ["The Dispossessed", "Solaris"]);

        let shorter: Vec<(i64, u64)> = Book::query()
            .join(Longer::query(), longer_by_the_author())
            .group_by(Longer::col(Book::id))
            .select((Longer::col(Book::id), db::count()))
            .order_by(Longer::col(Book::id).expr().asc())
            .get()
            .await?;
        assert_eq!(shorter, [(1, 2), (2, 1)]);

        let long_titles: Vec<String> = Longer::query()
            .filter(Longer::col(Book::pages).ge(200))
            .select(Longer::col(Book::title))
            .order_by(Longer::col(Book::id))
            .get()
            .await?;
        assert_eq!(long_titles, ["The Dispossessed", "Solaris"]);

        Ok(())
    })
    .await
}

/// A selection fills a struct by its fields' names, and each field has the type of what it reads.
async fn a_struct_takes_a_selection(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;

        let shelved: Vec<Shelved> = Book::query()
            .left_join(
                Author::query(),
                Book::author_id.eq(Author::id) & Author::country.eq("PL"),
            )
            .filter(Book::published.eq(true))
            .select(db::select_as!(Shelved {
                title: Book::title,
                author: Author::name,
            }))
            .order_by(Book::pages.desc())
            .limit(2)
            .get()
            .await?;
        assert_eq!(
            shelved,
            [
                Shelved {
                    title: "The Dispossessed".to_owned(),
                    author: None,
                },
                Shelved {
                    title: "Solaris".to_owned(),
                    author: Some("Stanislaw".to_owned()),
                },
            ]
        );

        // A field named by a raw identifier reads the column of its plain name.
        let kinds: Vec<Kind> = Book::query()
            .filter(Book::id.eq(4))
            .select(db::select_as!(Kind { r#type: Book::title }))
            .get()
            .await?;
        assert_eq!(
            kinds,
            [Kind {
                r#type: "Solaris".to_owned()
            }]
        );

        Ok(())
    })
    .await
}

/// Selections of one struct unite field by field, in whichever order each lists the fields.
async fn a_union_of_structs_matches_their_fields(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let book = |id: i64| {
            Book::query()
                .join(Author::query(), Book::author_id.eq(Author::id))
                .filter(Book::id.eq(id))
        };
        let straight = |id: i64| {
            book(id).select(db::select_as!(Shelved {
                title: Book::title,
                author: Author::country,
            }))
        };
        let swapped = |id: i64| {
            book(id).select(db::select_as!(Shelved {
                author: Author::country,
                title: Book::title,
            }))
        };
        let shelf = |title: &str, country: &str| Shelved {
            title: title.to_owned(),
            author: Some(country.to_owned()),
        };
        let all = [
            shelf("Solaris", "PL"),
            shelf("The Dispossessed", "US"),
            shelf("The Lathe of Heaven", "US"),
        ];

        let chained: Vec<Shelved> = straight(1)
            .union_all(straight(2))
            .union_all(swapped(4))
            .order_by("title")
            .get()
            .await?;
        assert_eq!(chained, all);

        let nested: Vec<Shelved> = straight(1)
            .union_all(swapped(2).union_all(swapped(4)))
            .order_by("title")
            .get()
            .await?;
        assert_eq!(nested, all);

        // A view's own query lists its columns in the same order.
        let chains: Vec<Chain> = Book::query()
            .filter(Book::id.eq(1))
            .select(db::select_as!(Chain {
                id: Book::id,
                depth: Book::pages,
            }))
            .derived()
            .query()
            .union_all(Book::query().filter(Book::id.eq(4)).select(db::select_as!(Chain {
                id: Book::id,
                depth: Book::pages,
            })))
            .order_by("id")
            .get()
            .await?;
        assert_eq!(chains, [Chain { id: 1, depth: 387 }, Chain { id: 4, depth: 204 }]);

        let shelved: Vec<Shelved> = book(1)
            .select(db::select_as!(Shelved {
                title: Book::title,
                author: Author::country,
            }))
            .union_all(book(4).select(db::select_as!(Shelved {
                author: Author::country,
                title: Book::title,
            })))
            .order_by("title")
            .get()
            .await?;
        assert_eq!(
            shelved,
            [
                Shelved {
                    title: "Solaris".to_owned(),
                    author: Some("PL".to_owned()),
                },
                Shelved {
                    title: "The Dispossessed".to_owned(),
                    author: Some("US".to_owned()),
                },
            ]
        );

        Ok(())
    })
    .await
}

/// The rows of a query that selects a view are a table of another query: a derived table, or a
/// common table expression.
async fn a_view_is_a_table_of_another_query(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let shelves = || {
            Book::query().group_by(Book::author_id).select(db::select_as!(Shelf {
                author_id: Book::author_id,
                pages: Book::pages.sum(),
                books: db::count(),
            }))
        };
        let ursula = Shelf {
            author_id: 1,
            pages: Some(591),
            books: 3,
        };

        let rows = shelves().order_by(Book::author_id).get().await?;
        assert_eq!(rows.first(), Some(&ursula));
        assert_eq!(rows.len(), 2);

        let books: Vec<(String, Option<u64>)> = Author::query()
            .left_join(shelves().derived(), Shelf::author_id.eq(Author::id))
            .select((Author::name, Shelf::books))
            .order_by(Author::id)
            .get()
            .await?;
        assert_eq!(
            books,
            [
                ("Ursula".to_owned(), Some(3)),
                ("Stanislaw".to_owned(), Some(1)),
                ("Nobody".to_owned(), None),
            ]
        );

        let prolific: Vec<String> = Author::query()
            .join(shelves().cte(), Shelf::author_id.eq(Author::id))
            .filter(Shelf::pages.gt(500))
            .pluck(Author::name)
            .await?;
        assert_eq!(prolific, ["Ursula"]);

        let large = shelves().cte().query().filter(Shelf::books.ge(2)).get().await?;
        assert_eq!(large, [ursula]);

        let named: Vec<(i64, String)> = shelves()
            .derived()
            .query()
            .join(Author::query(), Shelf::author_id.eq(Author::id))
            .select((Shelf::author_id, Author::name))
            .order_by(Shelf::pages.asc())
            .get()
            .await?;
        assert_eq!(named, [(2, "Stanislaw".to_owned()), (1, "Ursula".to_owned())]);

        Ok(())
    })
    .await
}

/// A window function reads the rows around each row, and a view of its values is what a query
/// filters by them.
async fn a_window_reads_the_rows_around_a_row(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;
        let by_author = db::window().partition_by(Book::author_id);
        let longest_first = by_author.clone().order_by(Book::pages.desc());

        let numbered: Vec<(String, u64, Option<i64>, u64)> = Book::query()
            .select((
                Book::title,
                db::row_number().over(longest_first.clone()),
                Book::pages.sum().over(by_author),
                db::count().over(db::window()),
            ))
            .order_by(Book::id)
            .get()
            .await?;
        assert_eq!(
            numbered,
            [
                ("The Dispossessed".to_owned(), 1, Some(591), 4),
                ("The Lathe of Heaven".to_owned(), 2, Some(591), 4),
                ("Draft".to_owned(), 3, Some(591), 4),
                ("Solaris".to_owned(), 1, Some(204), 4),
            ]
        );

        let by_stars = db::window().order_by(Review::stars.desc());
        let ranks: Vec<(i64, u64, u64)> = Review::query()
            .select((
                Review::id,
                db::rank().over(by_stars.clone()),
                db::dense_rank().over(by_stars.clone()),
            ))
            .order_by(db::rank().over(by_stars).desc())
            .order_by(Review::id)
            .get()
            .await?;
        assert_eq!(ranks, [(2, 4, 2), (1, 1, 1), (3, 1, 1), (4, 1, 1)]);

        let longest: Vec<Ranked> = Book::query()
            .select(db::select_as!(Ranked {
                title: Book::title,
                position: db::row_number().over(longest_first),
            }))
            .derived()
            .query()
            .filter(Ranked::position.eq(1))
            .order_by(Ranked::title)
            .get()
            .await?;
        assert_eq!(
            longest,
            [
                Ranked {
                    title: "Solaris".to_owned(),
                    position: 1,
                },
                Ranked {
                    title: "The Dispossessed".to_owned(),
                    position: 1,
                },
            ]
        );

        Ok(())
    })
    .await
}

/// A recursive view reads its own rows, until its query finds no more.
async fn a_recursive_view_reads_its_own_rows(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;

        let first = Book::query().filter(Book::id.eq(1)).select(db::select_as!(Chain {
            id: Book::id,
            depth: db::value(0_i64),
        }));
        let next = Book::query()
            .join(Chain::itself(), Book::id.eq(Chain::id + 1))
            .select(db::select_as!(Chain {
                id: Book::id,
                depth: Chain::depth + 1,
            }));
        // The union's limit is the expression's, which stops a walk that never ends. PostgreSQL
        // and MariaDB refuse one, rather than run without it.
        let start = first
            .clone()
            .union_all(next.clone())
            .limit(2)
            .recursive()
            .query()
            .select(Chain::id)
            .order_by(Chain::id)
            .get()
            .await;
        match db::default_connection()?.driver() {
            Driver::Postgres | Driver::MariaDb => assert!(start.is_err()),
            Driver::MySql | Driver::Sqlite => assert_eq!(start?, [1, 2]),
        }

        let chain = first.union_all(next).recursive();

        let depths: Vec<(i64, i64)> = chain
            .clone()
            .query()
            .select((Chain::id, Chain::depth))
            .order_by(Chain::id)
            .get()
            .await?;
        assert_eq!(depths, [(1, 0), (2, 1), (3, 2), (4, 3)]);

        let deep: Vec<String> = Book::query()
            .join(chain, Chain::id.eq(Book::id))
            .filter(Chain::depth.ge(2))
            .order_by(Book::id)
            .pluck(Book::title)
            .await?;
        assert_eq!(deep, ["Draft", "Solaris"]);

        Ok(())
    })
    .await
}

/// A `db::table` query reads a common table expression and a window by name, without checks.
async fn a_table_query_reads_expressions_and_windows(app: Application) -> laravel::Result<()> {
    app.scope(async || {
        library().await?;

        let totals = db::cte(
            db::table("books")
                .select(("author_id", col("pages").sum().alias("pages")))
                .group_by(["author_id"]),
            "totals",
        );
        let names: Vec<(String,)> = db::table("authors")
            .join(totals, col("totals.author_id").eq(col("authors.id")))
            .filter(col("totals.pages").gt(500))
            .select(["authors.name"])
            .get()
            .await?;
        assert_eq!(names, [("Ursula".to_owned(),)]);

        let first = db::table("books").select(["id"]).filter(col("id").eq(1));
        let next = db::table("books")
            .select(["books.id"])
            .join("chain", col("books.id").eq(col("chain.id") + 1));
        let chain: Vec<(i64,)> = db::table(db::recursive_cte(db::union_all([first, next]), "chain"))
            .order_by("id")
            .get()
            .await?;
        assert_eq!(chain, [(1,), (2,), (3,), (4,)]);

        let window = db::window().partition_by("author_id").order_by(col("pages").desc());
        let numbered: Vec<(i64, u64, i64)> = db::table("books")
            .select((
                col("id"),
                db::row_number().over(window).alias("position"),
                col("pages")
                    .sum()
                    .over(db::window().partition_by("author_id"))
                    .alias("author_pages"),
            ))
            .order_by("id")
            .get()
            .await?;
        assert_eq!(numbered, [(1, 1, 591), (2, 2, 591), (3, 3, 591), (4, 1, 204)]);

        // A typed expression is a named selection of a `db::table` query too.
        let doubled: Vec<(i64, i64)> = db::table("books")
            .filter(col("id").eq(3))
            .select((col("id"), (Book::pages * 2).alias("doubled")))
            .get()
            .await?;
        assert_eq!(doubled, [(3, 40)]);

        Ok(())
    })
    .await
}

on_each_database! {
    a_selection_types_the_rows => "typed_selection",
    a_join_adds_a_model_to_the_query => "typed_join",
    a_grouped_query_reads_groups_and_aggregates => "typed_groups",
    a_selection_is_a_typed_subquery => "typed_subquery",
    conditions_on_a_model_compose_at_run_time => "typed_conditions",
    a_subquery_reads_the_query_around_it => "typed_correlated",
    a_relation_is_a_condition_on_its_model => "typed_relations",
    a_right_join_makes_the_earlier_tables_optional => "typed_right_join",
    an_alias_reads_a_table_twice => "typed_alias",
    a_struct_takes_a_selection => "typed_struct",
    a_union_of_structs_matches_their_fields => "typed_struct_union",
    a_view_is_a_table_of_another_query => "typed_view",
    a_window_reads_the_rows_around_a_row => "typed_window",
    a_recursive_view_reads_its_own_rows => "typed_recursive",
    a_table_query_reads_expressions_and_windows => "table_expressions",
}
