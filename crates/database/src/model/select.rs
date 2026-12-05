//! What a model query selects, and the rows it then returns.

use std::future::Future;

use futures_util::stream::BoxStream;

use std::marker::PhantomData;

use super::typed::{ColumnType, Predicate, Typed};
use super::{Column, ComparableList, ComparableTo};
use crate::Result;
use crate::db::typed::{
    AggOwn, BareNull, Bool, Col, Concat, Cons, Facts, Fx, Has, Nil, No, Outer, OuterTables, ScopeTail, Sel, Simple,
    TableFacts, Ungrouped, ValidIn, Within,
};
use crate::db::{Builder, Condition, Exists, Expr, FromRow, IntoExpr, Selection, exists_unchecked, union, union_all};

/// What [`select`](Builder::select) of a model query accepts: a column of the query's tables, an
/// expression over them, or a tuple of those.
///
/// The query's rows then have the selection's types. What a query reads through a `left_join` is
/// an `Option`, unless an aggregate reads it.
///
/// ```compile_fail
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64, pub name: String }
/// # #[model] pub struct Post { pub id: i64, pub title: String }
/// let titles = User::query().select(Post::title);
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be selected by this query",
    label = "expected columns or expressions over the query's tables",
    note = "pass a column such as `Post::title`, an expression such as `Post::votes.sum()`, or a tuple of them"
)]
pub trait Select<S, I> {
    /// The type of a row.
    type Out;
    /// The columns read outside an aggregate.
    type Bare;
    /// Whether the selection holds an aggregate.
    type Agg: Bool;

    #[doc(hidden)]
    fn __push(self, columns: &mut Vec<Selection>);
}

/// The selection of a query that selects `X`.
#[doc(hidden)]
pub type Selected<X, S, I> = Sel<<X as Select<S, I>>::Out, <X as Select<S, I>>::Bare, <X as Select<S, I>>::Agg>;

/// `T`, as an `Option` when `N` says that the value may be NULL.
type Read<T, N> = <<N as Bool>::Or<<T as ColumnType>::Null> as Bool>::Wrap<<T as ColumnType>::Base>;

impl<N, T: ColumnType, C, S: Has<N, I>, I> Select<S, I> for Column<N, T, C> {
    type Out = Read<T, S::Null>;
    type Bare = Cons<Col<N, C>, Nil>;
    type Agg = No;

    fn __push(self, columns: &mut Vec<Selection>) {
        columns.push(self.into());
    }
}

impl<T: ColumnType, F: Facts, S, I, J, K> Select<S, (I, J, K)> for Typed<T, F>
where
    F::Tables: Within<S, I>,
    F::Bare: BareNull<S, J>,
    Fx<F::Tables, F::Bare, F::Agg>: AggOwn<S, K>,
{
    type Out = Read<T, <F::Bare as BareNull<S, J>>::Null>;
    type Bare = F::Bare;
    type Agg = F::Agg;

    fn __push(self, columns: &mut Vec<Selection>) {
        columns.push(self.into());
    }
}

// A tuple's facts are those of its items folded pairwise.
#[doc(hidden)]
#[derive(Debug)]
pub struct End;

#[doc(hidden)]
#[derive(Debug)]
pub struct Pair<A, B>(pub A, pub B);

/// A selection under the name of the field that reads it.
#[doc(hidden)]
#[derive(Debug)]
pub struct Named<X>(pub X, pub &'static str);

impl<S, I, X: Select<S, I>> Select<S, I> for Named<X> {
    type Out = X::Out;
    type Bare = X::Bare;
    type Agg = X::Agg;

    fn __push(self, columns: &mut Vec<Selection>) {
        let start = columns.len();
        self.0.__push(columns);
        if let [selection] = &mut columns[start..] {
            let field = self.1.strip_prefix("r#").unwrap_or(self.1);
            selection.alias = Some(field.to_owned());
        }
    }
}

/// The selection of the fields of the struct `R`, which [`select_as!`](crate::db::select_as)
/// builds. `F` builds an `R` from the selected values, so it holds each field's type.
pub struct SelectAs<R, X, F> {
    columns: X,
    marker: PhantomData<fn() -> (R, F)>,
}

impl<R, X: std::fmt::Debug, F> std::fmt::Debug for SelectAs<R, X, F> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.columns.fmt(formatter)
    }
}

#[doc(hidden)]
pub fn __select_as<R, X, F>(columns: X, _fields: F) -> SelectAs<R, X, F> {
    SelectAs {
        columns,
        marker: PhantomData,
    }
}

impl<S, I, R, X: Select<S, I>, F: Fn(X::Out) -> R> Select<S, I> for SelectAs<R, X, F> {
    type Out = R;
    type Bare = X::Bare;
    type Agg = X::Agg;

    fn __push(self, columns: &mut Vec<Selection>) {
        let start = columns.len();
        self.columns.__push(columns);
        // A union matches its queries' columns by position, so every selection of a struct lists
        // its fields in one order, whichever order it was written in.
        columns[start..].sort_by(|left, right| left.alias.cmp(&right.alias));
    }
}

/// Select columns or expressions into the fields of a struct, as
/// [`select`](crate::db::Builder::select) takes them.
///
/// The query then returns the struct, which reads each column by its field's name, as a struct
/// that derives [`FromRow`](crate::db::FromRow) does. Each field has the type of what it selects,
/// so a column read through a `left_join` needs an `Option` field. The query selects the fields
/// in the order of their names rather than as written, so that the selections of one struct
/// unite, which matters to code that reads the query's columns by position. A field that
/// `#[db(rename = "..")]` reads under another name isn't selected under that name, so leave the
/// attribute out of a struct that `select_as!` fills.
///
/// ```no_run
/// # use laravel::db;
/// # use laravel::model::model;
/// # #[model] pub struct Author { pub id: i64, pub name: String }
/// # #[model] pub struct Book { pub id: i64, pub author_id: i64, pub title: String }
/// #[derive(db::FromRow)]
/// struct Shelved {
///     title: String,
///     author: String,
/// }
///
/// # async fn example() -> laravel::Result<()> {
/// let books: Vec<Shelved> = Book::query()
///     .join(Author::query(), Book::author_id.eq(Author::id))
///     .select(db::select_as!(Shelved { title: Book::title, author: Author::name }))
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
///
/// A field of another type than its column doesn't compile:
///
/// ```compile_fail
/// # use laravel::db;
/// # use laravel::model::model;
/// # #[model] pub struct Book { pub id: i64, pub title: String }
/// #[derive(db::FromRow)]
/// struct Shelved {
///     title: i64,
/// }
///
/// let books = Book::query().select(db::select_as!(Shelved { title: Book::title }));
/// ```
#[macro_export]
#[doc(hidden)]
macro_rules! __db_select_as {
    (@columns) => { $crate::model::__End };
    (@columns $field:ident : $value:expr $(, $fields:ident : $values:expr)*) => {
        $crate::model::__Pair(
            $crate::model::__Named($value, ::core::stringify!($field)),
            $crate::__db_select_as!(@columns $($fields : $values),*),
        )
    };
    (@fields) => { () };
    (@fields $field:ident $(, $fields:ident)*) => { ($field, $crate::__db_select_as!(@fields $($fields),*)) };
    ($($row:ident)::+ { $($field:ident : $value:expr),+ $(,)? }) => {
        $crate::model::__select_as::<$($row)::+, _, _>(
            $crate::__db_select_as!(@columns $($field : $value),+),
            |$crate::__db_select_as!(@fields $($field),+)| $($row)::+ { $($field),+ },
        )
    };
}

impl<S> Select<S, ()> for End {
    type Out = ();
    type Bare = Nil;
    type Agg = No;

    fn __push(self, _columns: &mut Vec<Selection>) {}
}

impl<S, A: Select<S, IA>, B: Select<S, IB>, IA, IB> Select<S, (IA, IB)> for Pair<A, B>
where
    A::Bare: Concat<B::Bare>,
{
    type Out = (A::Out, B::Out);
    type Bare = <A::Bare as Concat<B::Bare>>::Out;
    type Agg = <A::Agg as Bool>::Or<B::Agg>;

    fn __push(self, columns: &mut Vec<Selection>) {
        self.0.__push(columns);
        self.1.__push(columns);
    }
}

macro_rules! nested {
    () => { End };
    ($head:ty $(, $rest:ty)*) => { Pair<$head, nested!($($rest),*)> };
}

macro_rules! nested_index {
    () => { () };
    ($head:ty $(, $rest:ty)*) => { ($head, nested_index!($($rest),*)) };
}

macro_rules! select_tuples {
    ($(($item:ident $index:ident $position:tt)),+) => {
        impl<S, $($item, $index),+> Select<S, ($($index,)+)> for ($($item,)+)
        where
            $($item: Select<S, $index>,)+
            nested!($($item),+): Select<S, nested_index!($($index),+)>,
        {
            type Out = ($($item::Out,)+);
            type Bare = <nested!($($item),+) as Select<S, nested_index!($($index),+)>>::Bare;
            type Agg = <nested!($($item),+) as Select<S, nested_index!($($index),+)>>::Agg;

            fn __push(self, columns: &mut Vec<Selection>) {
                $(self.$position.__push(columns);)+
            }
        }
    };
}

select_tuples!((A IA 0), (B IB 1));
select_tuples!((A IA 0), (B IB 1), (C IC 2));
select_tuples!((A IA 0), (B IB 1), (C IC 2), (D ID 3));
select_tuples!((A IA 0), (B IB 1), (C IC 2), (D ID 3), (E IE 4));
select_tuples!((A IA 0), (B IB 1), (C IC 2), (D ID 3), (E IE 4), (F IF 5));
select_tuples!((A IA 0), (B IB 1), (C IC 2), (D ID 3), (E IE 4), (F IF 5), (G IG 6));
select_tuples!((A IA 0), (B IB 1), (C IC 2), (D ID 3), (E IE 4), (F IF 5), (G IG 6), (H IH 7));

impl<M: TableFacts, S, Mo, Se> Builder<M, S, Mo, Se> {
    /// Select columns or expressions instead of the model's rows.
    ///
    /// The query then returns rows of the selection's types, and no longer returns models. A
    /// column read through a `left_join` is an `Option`.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct Post { pub id: i64, pub user_id: i64, pub title: String, pub votes: i64 }
    /// # async fn example() -> laravel::Result<()> {
    /// let titles: Vec<(i64, String)> = Post::query().select((Post::id, Post::title)).get().await?;
    ///
    /// let votes: Vec<(i64, Option<i64>)> = Post::query()
    ///     .group_by(Post::user_id)
    ///     .select((Post::user_id, Post::votes.sum()))
    ///     .get()
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// A grouped query selects its grouped columns and aggregates:
    ///
    /// ```compile_fail
    /// # use laravel::model::model;
    /// # #[model] pub struct Post { pub id: i64, pub user_id: i64, pub title: String }
    /// # async fn example() -> laravel::Result<()> {
    /// let rows = Post::query().group_by(Post::user_id).select(Post::title).get().await?;
    /// # Ok(()) }
    /// ```
    pub fn select<X: Select<S, I>, I>(mut self, selection: X) -> Builder<M, S, Mo, Selected<X, S, I>> {
        self.select.columns.clear();
        selection.__push(&mut self.select.columns);
        self.eager.clear();
        // The rows are no longer models, so `distinct` and `count` read the selection.
        self.model_table = None;
        self.restated()
    }
}

impl<M: TableFacts, S, Mo, Out, B, A> Builder<M, S, Mo, Sel<Out, B, A>> {
    /// The query as the `db::table` query that runs it.
    fn checked<I>(&self) -> Builder
    where
        Sel<Out, B, A>: ValidIn<Mo, I>,
    {
        let mut query = self.retyped::<()>();
        // A query of aggregates alone returns one row, and the database refuses to order it by a column.
        if <Sel<Out, B, A> as ValidIn<Mo, I>>::AGGREGATES {
            query.select.order_by.clear();
        }
        query
    }

    /// Runs the query and returns every row.
    ///
    /// # Errors
    ///
    /// Returns an error when the connection can't be resolved, the query fails, or a row can't be
    /// read.
    #[track_caller]
    pub fn get<I>(&self) -> impl Future<Output = Result<Vec<Out>>> + use<M, S, Mo, Out, B, A, I>
    where
        Out: FromRow,
        Sel<Out, B, A>: ValidIn<Mo, I>,
    {
        self.checked().called_at(self.call_site()).get()
    }

    /// Runs the query and returns the first row, or `None` when no row matches.
    ///
    /// # Errors
    ///
    /// Returns an error when the connection can't be resolved, the query fails, or the row can't
    /// be read.
    #[track_caller]
    pub fn first<I>(&self) -> impl Future<Output = Result<Option<Out>>> + use<M, S, Mo, Out, B, A, I>
    where
        Out: FromRow,
        Sel<Out, B, A>: ValidIn<Mo, I>,
    {
        self.checked().called_at(self.call_site()).first()
    }

    /// Runs the query and returns its only row.
    ///
    /// # Errors
    ///
    /// Returns [`RecordNotFound`](crate::db::RecordNotFound) when no row matches,
    /// [`MultipleRecordsFound`](crate::db::MultipleRecordsFound) when several do, and an error
    /// when the connection can't be resolved, the query fails, or the row can't be read.
    #[track_caller]
    pub fn sole<I>(&self) -> impl Future<Output = Result<Out>> + use<M, S, Mo, Out, B, A, I>
    where
        Out: FromRow,
        Sel<Out, B, A>: ValidIn<Mo, I>,
    {
        self.checked().called_at(self.call_site()).sole()
    }

    /// Runs the query and returns its rows as a stream, which reads them from the database as it
    /// is polled.
    #[track_caller]
    pub fn cursor<I>(&self) -> BoxStream<'static, Result<Out>>
    where
        Out: FromRow + Send + 'static,
        Sel<Out, B, A>: ValidIn<Mo, I>,
    {
        self.checked().called_at(self.call_site()).cursor()
    }

    /// The rows of this query and of `other`, without duplicate rows. Both queries select rows of
    /// the same type, whichever models they read.
    ///
    /// The union reads no table, so it takes no typed column. It orders by the name of a selected
    /// column, as in `.order_by("title")`.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64, pub email: String }
    /// # #[model] pub struct Lead { pub id: i64, pub email: String }
    /// # async fn example() -> laravel::Result<()> {
    /// let emails: Vec<String> = User::query()
    ///     .select(User::email)
    ///     .union(Lead::query().select(Lead::email))
    ///     .order_by("email")
    ///     .get()
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// ```compile_fail
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64, pub email: String }
    /// # #[model] pub struct Lead { pub id: i64, pub email: String }
    /// let rows = User::query().select(User::email).union(Lead::query().select(Lead::id));
    /// ```
    pub fn union<N: TableFacts, S2, Mo2, B2, A2, I, J>(
        self,
        other: Builder<N, S2, Mo2, Sel<Out, B2, A2>>,
    ) -> Union<M, Out>
    where
        Sel<Out, B, A>: ValidIn<Mo, I>,
        Sel<Out, B2, A2>: ValidIn<Mo2, J>,
    {
        union([self.into_table_query(), other.into_table_query()])
            .retyped::<M>()
            .restated()
    }

    /// The rows of this query and of `other`, keeping duplicate rows. Otherwise it works as
    /// [`union`](Self::union) does.
    pub fn union_all<N: TableFacts, S2, Mo2, B2, A2, I, J>(
        self,
        other: Builder<N, S2, Mo2, Sel<Out, B2, A2>>,
    ) -> Union<M, Out>
    where
        Sel<Out, B, A>: ValidIn<Mo, I>,
        Sel<Out, B2, A2>: ValidIn<Mo2, J>,
    {
        union_all([self.into_table_query(), other.into_table_query()])
            .retyped::<M>()
            .restated()
    }

    /// The query as a `db::table` query, for the methods that only such a query has, such as
    /// `paginate` and `chunk`. The compiler has checked the query, and checks nothing added to it
    /// from here on.
    pub fn into_table_query<I>(self) -> Builder
    where
        Sel<Out, B, A>: ValidIn<Mo, I>,
    {
        self.checked()
    }
}

/// The union of two selections of `Out` rows, which reads no table of its own.
pub type Union<M, Out> = Builder<M, Nil, Ungrouped, Sel<Out, Nil, No>>;

/// What a subquery reads from the query around it.
type Free<S> = Fx<<S as ScopeTail>::Free, <S as ScopeTail>::FreeBare, No>;

impl<M: TableFacts, S: ScopeTail, Mo, Se: ValidIn<Mo, I>, I> Exists<I> for Builder<M, S, Mo, Se> {
    type Condition = Predicate<Simple<Free<S>>>;

    fn __exists(self) -> Self::Condition {
        Predicate::new(exists_unchecked(self))
    }
}

impl<M: TableFacts, T, Se> Builder<M, Cons<T, Nil>, Ungrouped, Se> {
    /// Lets the query read the tables `O` of the query around it, as a correlated subquery does.
    /// `O` is a model, or a tuple of up to three.
    ///
    /// What the subquery becomes, such as [`exists`](crate::db::exists) or
    /// [`scalar`](Builder::scalar), then only fits a query of those tables:
    ///
    /// ```compile_fail
    /// # use laravel::db;
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64 }
    /// # #[model] pub struct Post { pub id: i64 }
    /// # #[model] pub struct Order { pub id: i64, pub user_id: i64 }
    /// let orders = Order::query().correlated::<User>().filter(Order::user_id.eq(User::id));
    /// let posts = Post::query().filter(db::exists(orders));
    /// ```
    ///
    /// Without it, a subquery reads its own tables only:
    ///
    /// ```compile_fail
    /// # use laravel::model::model;
    /// # #[model] pub struct User { pub id: i64 }
    /// # #[model] pub struct Order { pub id: i64, pub user_id: i64 }
    /// let orders = Order::query().filter(Order::user_id.eq(User::id));
    /// ```
    pub fn correlated<O: OuterTables>(self) -> Builder<M, Cons<T, Outer<O::Scope>>, Ungrouped, Se> {
        self.restated()
    }
}

/// A model query that selects one value, as a subquery. The value has the column's kind of type,
/// so a query that selects text doesn't compare with a number.
impl<T, M, S, Mo, Out, B, A> ComparableTo<T> for Builder<M, S, Mo, Sel<Out, B, A>>
where
    T: ColumnType,
    M: TableFacts,
    S: ScopeTail,
    Out: ColumnType<Kind = T::Kind>,
    Sel<Out, B, A>: ValidIn<Mo, ()>,
{
    type Facts = Free<S>;
}

impl<T, M, S, Mo, Out, B, A> ComparableList<T> for Builder<M, S, Mo, Sel<Out, B, A>>
where
    T: ColumnType,
    M: TableFacts,
    S: ScopeTail,
    Out: ColumnType<Kind = T::Kind>,
    Sel<Out, B, A>: ValidIn<Mo, ()>,
{
    type Facts = Free<S>;

    fn __in(self, column: Expr) -> Condition {
        column.is_in(self)
    }
}

impl<M: TableFacts, S: ScopeTail, Mo, Out: ColumnType, B, A> Builder<M, S, Mo, Sel<Out, B, A>> {
    /// The query's single value as an expression, which is NULL when the query has no row.
    ///
    /// ```no_run
    /// # use laravel::model::model;
    /// # #[model] pub struct Post { pub id: i64, pub votes: i64 }
    /// # async fn example() -> laravel::Result<()> {
    /// let average = Post::query().select(Post::votes.avg()).scalar();
    /// let popular = Post::query().filter(Post::votes.expr().gt(average)).get().await?;
    /// # Ok(()) }
    /// ```
    pub fn scalar<I>(self) -> Typed<Option<Out::Base>, Free<S>>
    where
        Sel<Out, B, A>: ValidIn<Mo, I>,
    {
        Typed::new(self.into_expr())
    }
}
