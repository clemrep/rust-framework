//! Views: the rows of a query as a table that another query reads, either as a derived table or
//! as a common table expression.

use std::fmt;
use std::marker::PhantomData;

use crate::db::typed::{
    Cons, Nil, No, Nullable, Nullify, Own, RowOf, ScopeTail, Sel, TableFacts, Ungrouped, Unselected, ValidIn,
};
use crate::db::{Builder, Expr, FromRow, JoinSource, On, RightJoinSource, Source, cte, recursive_cte, sub};

/// A struct that names the columns of a query's rows, which `#[view]` implements.
///
/// A query that selects a view with [`select_as!`](crate::db::select_as) returns the struct. Its
/// [`derived`](Builder::derived), [`cte`](Builder::cte), and [`recursive`](Builder::recursive)
/// make the rows a table, whose columns another query reads as it reads a model's.
///
/// ```no_run
/// # use laravel::db;
/// # use laravel::model::{model, view};
/// # #[model] pub struct Author { pub id: i64, pub name: String }
/// # #[model] pub struct Book { pub id: i64, pub author_id: i64, pub pages: i64 }
/// #[view]
/// pub struct Shelf {
///     pub author_id: i64,
///     pub pages: Option<i64>,
/// }
///
/// # async fn example() -> laravel::Result<()> {
/// let shelves = Book::query()
///     .group_by(Book::author_id)
///     .select(db::select_as!(Shelf { author_id: Book::author_id, pages: Book::pages.sum() }));
///
/// let readers: Vec<(String, Option<i64>)> = Author::query()
///     .join(shelves.cte(), Shelf::author_id.eq(Author::id))
///     .filter(Shelf::pages.gt(1000))
///     .select((Author::name, Shelf::pages))
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
///
/// A view's columns have the names of its fields, which `select_as!` selects them under, so a
/// field can't name another column:
///
/// ```compile_fail
/// # use laravel::model::view;
/// #[view]
/// pub struct Shelf {
///     #[column("writer")]
///     pub author_id: i64,
/// }
/// ```
///
/// A query that doesn't read the view can't read its columns:
///
/// ```compile_fail
/// # use laravel::model::{model, view};
/// # #[model] pub struct Author { pub id: i64, pub name: String }
/// #[view]
/// pub struct Shelf {
///     pub author_id: i64,
/// }
///
/// let authors = Author::query().filter(Shelf::author_id.eq(Author::id));
/// ```
pub trait View: TableFacts + FromRow {
    /// The name that a query reads the rows under.
    const NAME: &'static str;
    #[doc(hidden)]
    const __COLUMNS: &'static [&'static str];
}

/// The rows of the view `V` as a table, which a query joins or reads from.
pub struct ViewTable<V> {
    on: On,
    source: Source,
    marker: PhantomData<fn() -> V>,
}

impl<V> Clone for ViewTable<V> {
    fn clone(&self) -> Self {
        Self {
            on: self.on.clone(),
            source: self.source.clone(),
            marker: PhantomData,
        }
    }
}

impl<V> fmt::Debug for ViewTable<V> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.source.fmt(formatter)
    }
}

/// A query of the rows of the view `V`.
pub type ViewQuery<V> = Builder<V, Own<V>, Ungrouped, Sel<V, Cons<RowOf<V>, Nil>, No>>;

impl<V: View> ViewTable<V> {
    #[doc(hidden)]
    pub fn __itself() -> Self {
        Self {
            on: On::Default,
            source: Source::from(V::NAME),
            marker: PhantomData,
        }
    }

    /// Start a query of the view's rows, on the connection of the query that defines them.
    ///
    /// ```no_run
    /// # use laravel::db;
    /// # use laravel::model::{model, view};
    /// # #[model] pub struct Post { pub id: i64, pub user_id: i64, pub votes: i64 }
    /// #[view]
    /// pub struct Ranked {
    ///     pub id: i64,
    ///     pub position: u64,
    /// }
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let window = db::window().partition_by(Post::user_id).order_by(Post::votes.desc());
    /// let top: Vec<Ranked> = Post::query()
    ///     .select(db::select_as!(Ranked { id: Post::id, position: db::row_number().over(window) }))
    ///     .derived()
    ///     .query()
    ///     .filter(Ranked::position.le(3))
    ///     .get()
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// The query selects the view's columns in the order of their names, as `select_as!` does.
    pub fn query(self) -> ViewQuery<V> {
        let mut query = Builder::new(self.on, self.source);
        // Named, because a join would add its columns to `*`, and the view reads its own by name.
        query.select.columns = V::__COLUMNS
            .iter()
            .map(|column| Expr::qualified(V::NAME, column).into())
            .collect();
        query
    }
}

impl<M: TableFacts, S, V: View> JoinSource<M, S> for ViewTable<V> {
    type Inner = Cons<V, S>;
    type Left = Cons<Nullable<V>, S>;

    fn __into_source(self) -> Source {
        self.source
    }
}

impl<M: TableFacts, S: Nullify, V: View> RightJoinSource<M, S> for ViewTable<V> {
    type Right = Cons<V, S::Out>;
    type Selection<Se> = Unselected;
}

impl<M: TableFacts, S: ScopeTail<Free = Nil>, Mo, V: View, B, A> Builder<M, S, Mo, Sel<V, B, A>> {
    /// The query's rows as a derived table, which is a subquery that another query joins or reads
    /// from under the view's name.
    pub fn derived<I>(self) -> ViewTable<V>
    where
        Sel<V, B, A>: ValidIn<Mo, I>,
    {
        self.table(|query| sub(query, V::NAME))
    }

    /// The query's rows as a common table expression, which the query that reads it defines once
    /// in its `with` clause.
    pub fn cte<I>(self) -> ViewTable<V>
    where
        Sel<V, B, A>: ValidIn<Mo, I>,
    {
        self.table(|query| cte(query, V::NAME))
    }

    /// As [`cte`](Self::cte), for a query that reads its own rows.
    ///
    /// The query is a [`union_all`](Self::union_all) or a [`union`](Self::union). Its first query
    /// gives the first rows. The next one joins the view's `itself()` to find more, until it
    /// finds none. Only such a query reads `itself()`.
    ///
    /// ```no_run
    /// # use laravel::db;
    /// # use laravel::model::{model, view};
    /// # #[model] pub struct Category { pub id: i64, pub parent_id: Option<i64>, pub name: String }
    /// #[view]
    /// pub struct Branch {
    ///     pub id: i64,
    ///     pub depth: i64,
    /// }
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let roots = Category::query()
    ///     .filter(Category::parent_id.is_null())
    ///     .select(db::select_as!(Branch { id: Category::id, depth: db::value(0_i64) }));
    /// let children = Category::query()
    ///     .join(Branch::itself(), Category::parent_id.eq(Branch::id))
    ///     .select(db::select_as!(Branch { id: Category::id, depth: Branch::depth + 1 }));
    ///
    /// let tree: Vec<Branch> = roots.union_all(children).recursive().query().get().await?;
    /// # Ok(()) }
    /// ```
    pub fn recursive<I>(self) -> ViewTable<V>
    where
        Sel<V, B, A>: ValidIn<Mo, I>,
    {
        self.table(|query| recursive_cte(query, V::NAME))
    }

    fn table<I>(self, source: impl FnOnce(Builder) -> Source) -> ViewTable<V>
    where
        Sel<V, B, A>: ValidIn<Mo, I>,
    {
        ViewTable {
            on: self.on.clone(),
            source: source(self.into_table_query()),
            marker: PhantomData,
        }
    }
}
