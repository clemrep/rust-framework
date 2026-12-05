//! Window functions, which compute a value for each row from the rows around it.

use std::fmt;
use std::marker::PhantomData;

use super::Column;
use super::select::Select;
use super::typed::{OrderBy, Typed};
use crate::db::typed::{AggOwn, Facts, Fx, List, Lit, Merge, Merged, Nil, OfColumn, Over, Rows, Within, Yes};
use crate::db::{Decode, Direction, Expr, ExprKind, IntoColumn, IntoExpr, Order, Raw, Selection, WindowFunction};

/// The rows that a window function reads for each row: those of the row's partition, in an order.
///
/// [`window`] starts one. `F` is what its columns read, which a model query checks.
pub struct Window<F = Lit> {
    partition: Vec<Expr>,
    order: Vec<Order>,
    marker: PhantomData<fn() -> F>,
}

impl<F> Clone for Window<F> {
    fn clone(&self) -> Self {
        Self {
            partition: self.partition.clone(),
            order: self.order.clone(),
            marker: PhantomData,
        }
    }
}

impl<F> fmt::Debug for Window<F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Window")
            .field("partition", &self.partition)
            .field("order", &self.order)
            .finish()
    }
}

/// Start a window over every row of the query. Narrow it with
/// [`partition_by`](Window::partition_by), and order it with [`order_by`](Window::order_by).
///
/// ```no_run
/// # use laravel::db;
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub user_id: i64, pub votes: i64 }
/// # async fn example() -> laravel::Result<()> {
/// let by_author = db::window().partition_by(Post::user_id);
///
/// let ranked: Vec<(i64, u64, Option<i64>)> = Post::query()
///     .select((
///         Post::id,
///         db::rank().over(by_author.clone().order_by(Post::votes.desc())),
///         Post::votes.sum().over(by_author),
///     ))
///     .get()
///     .await?;
/// # Ok(()) }
/// ```
///
/// A window reads the tables of its query only:
///
/// ```compile_fail
/// # use laravel::db;
/// # use laravel::model::model;
/// # #[model] pub struct User { pub id: i64 }
/// # #[model] pub struct Post { pub id: i64, pub user_id: i64, pub votes: i64 }
/// let numbered = User::query().select(db::row_number().over(db::window().order_by(Post::votes.desc())));
/// ```
///
/// A database computes a window after it filters, so a window isn't a condition. Select it into a
/// [view](crate::model::View), and filter the view's rows:
///
/// ```compile_fail
/// # use laravel::db;
/// # use laravel::model::model;
/// # #[model] pub struct Post { pub id: i64, pub user_id: i64, pub votes: i64 }
/// let first = Post::query().filter(db::row_number().over(db::window().order_by(Post::votes.desc())).eq(1));
/// ```
#[must_use]
pub const fn window() -> Window {
    Window {
        partition: Vec::new(),
        order: Vec::new(),
        marker: PhantomData,
    }
}

impl<F: Facts> Window<F> {
    /// Keeps to the rows that have the same `column` as the row. Each call adds a column.
    #[must_use]
    pub fn partition_by<P: WindowColumn>(mut self, column: P) -> Window<Merged<F, P::Facts>>
    where
        F: Merge<P::Facts>,
    {
        self.partition.push(column.__into_window_column());
        self.retyped()
    }

    /// Orders the window's rows, which a ranking numbers in that order, and which a running
    /// aggregate reads up to the row. Each call adds an ordering.
    #[must_use]
    pub fn order_by<O: WindowOrder>(mut self, order: O) -> Window<Merged<F, O::Facts>>
    where
        F: Merge<O::Facts>,
    {
        self.order.push(order.__into_window_order());
        self.retyped()
    }

    fn retyped<G>(self) -> Window<G> {
        Window {
            partition: self.partition,
            order: self.order,
            marker: PhantomData,
        }
    }
}

/// A column that a window is partitioned by: a model's column, a typed expression, or a name or
/// an untyped expression, which no query checks.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't partition a window",
    label = "expected a column or an expression",
    note = "pass a column such as `Post::user_id`"
)]
pub trait WindowColumn {
    /// What the column reads.
    type Facts: Facts;

    #[doc(hidden)]
    fn __into_window_column(self) -> Expr;
}

impl<N, T, C> WindowColumn for Column<N, T, C> {
    type Facts = OfColumn<N, C>;

    fn __into_window_column(self) -> Expr {
        self.__expr()
    }
}

impl<T, F: Facts> WindowColumn for Typed<T, F> {
    type Facts = F;

    fn __into_window_column(self) -> Expr {
        self.expr
    }
}

/// An ordering of a window's rows: a typed ordering such as `Post::votes.desc()`, a column, or a
/// name or an untyped ordering, which no query checks.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't order a window",
    label = "expected an ordering",
    note = "pass an ordering such as `Post::votes.desc()`"
)]
pub trait WindowOrder {
    /// What the ordering reads.
    type Facts: Facts;

    #[doc(hidden)]
    fn __into_window_order(self) -> Order;
}

impl<F: Facts> WindowOrder for OrderBy<F> {
    type Facts = F;

    fn __into_window_order(self) -> Order {
        self.order
    }
}

impl<N, T, C> WindowOrder for Column<N, T, C> {
    type Facts = OfColumn<N, C>;

    fn __into_window_order(self) -> Order {
        self.__expr().asc()
    }
}

impl<T, F: Facts> WindowOrder for Typed<T, F> {
    type Facts = F;

    fn __into_window_order(self) -> Order {
        self.expr.asc()
    }
}

macro_rules! unchecked_window_items {
    ($($type:ty),*) => { $(
        impl WindowColumn for $type {
            type Facts = Lit;

            fn __into_window_column(self) -> Expr {
                self.into_column()
            }
        }

        impl WindowOrder for $type {
            type Facts = Lit;

            fn __into_window_order(self) -> Order {
                self.into()
            }
        }
    )* };
}

unchecked_window_items!(&str, String, Expr, Raw);

impl WindowOrder for Order {
    type Facts = Lit;

    fn __into_window_order(self) -> Order {
        self
    }
}

/// A function that numbers the rows of a window, which [`row_number`], [`rank`], and
/// [`dense_rank`] return. It computes nothing until it is [`over`](Self::over) a window.
#[derive(Clone, Copy, Debug)]
#[must_use = "a ranking computes nothing until it is over a window"]
pub struct Ranking(Function);

#[derive(Clone, Copy, Debug)]
enum Function {
    RowNumber,
    Rank,
    DenseRank,
}

/// Numbers the rows of a window from 1, in the window's order (`ROW_NUMBER()`).
pub const fn row_number() -> Ranking {
    Ranking(Function::RowNumber)
}

/// Ranks the rows of a window from 1, in the window's order. Rows that tie share a rank, and the
/// next rank skips as many numbers as rows tied (`RANK()`).
pub const fn rank() -> Ranking {
    Ranking(Function::Rank)
}

/// Ranks the rows of a window as [`rank`] does, without skipping a number after a tie
/// (`DENSE_RANK()`).
pub const fn dense_rank() -> Ranking {
    Ranking(Function::DenseRank)
}

impl Ranking {
    /// The ranking of each row in `window`.
    pub fn over<F>(self, window: Window<F>) -> Windowed<u64, F> {
        let function = match self.0 {
            Function::RowNumber => WindowFunction::RowNumber,
            Function::Rank => WindowFunction::Rank,
            Function::DenseRank => WindowFunction::DenseRank,
        };
        Windowed::new(Expr(ExprKind::Window(function, window.partition, window.order)))
    }
}

/// An aggregate over the tables `N`, such as `Post::votes.sum()` or `db::count()`.
impl<T, N: List + Rows<Out: List>> Typed<T, Fx<N, Nil, Yes>> {
    /// This aggregate over each row's `window`, instead of over the query's rows or groups. With
    /// an ordered window, it aggregates the rows up to the row, as a running total does.
    ///
    /// It reads its columns from each row. A grouped query therefore takes it only when grouped
    /// by the key of the table it reads.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers build the window inline, as for a ranking"
    )]
    pub fn over<W>(self, window: Window<W>) -> Windowed<T, Merged<Over<N>, W>>
    where
        Over<N>: Merge<W>,
    {
        Windowed::new(self.expr.over_window(&window.partition, &window.order))
    }
}

impl Expr {
    /// This expression with its aggregates over each row's `window`, for a `db::table` query,
    /// which doesn't check it: `col("total").sum().over(db::window().partition_by("user_id"))`.
    ///
    /// An expression without an aggregate reads no window, and stays as it is.
    #[must_use]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers build the window inline, as for a ranking"
    )]
    pub fn over<W>(self, window: Window<W>) -> Self {
        self.over_window(&window.partition, &window.order)
    }
}

/// The value of a window function, of type `T`, which reads what `F` says.
///
/// A model query selects it and orders by it. It isn't a condition, because a database computes a
/// window after it filters the rows.
pub struct Windowed<T, F> {
    expr: Expr,
    marker: PhantomData<fn() -> (T, F)>,
}

impl<T, F> Clone for Windowed<T, F> {
    fn clone(&self) -> Self {
        Self::new(self.expr.clone())
    }
}

impl<T, F> fmt::Debug for Windowed<T, F> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.expr.fmt(formatter)
    }
}

impl<T, F> Windowed<T, F> {
    const fn new(expr: Expr) -> Self {
        Self {
            expr,
            marker: PhantomData,
        }
    }

    /// Returns the expression without its type and what it reads, which a query then no longer
    /// checks.
    #[must_use]
    pub fn unchecked(self) -> Expr {
        self.expr
    }

    /// Selects the value under a name, in a `db::table` query.
    pub fn alias(self, alias: impl Into<String>) -> Selection {
        self.expr.alias(alias)
    }

    /// Orders by this value, smallest first.
    pub fn asc(self) -> OrderBy<F>
    where
        T: Decode,
    {
        self.order(Direction::Asc)
    }

    /// Orders by this value, largest first.
    pub fn desc(self) -> OrderBy<F>
    where
        T: Decode,
    {
        self.order(Direction::Desc)
    }

    fn order(self, direction: Direction) -> OrderBy<F>
    where
        T: Decode,
    {
        OrderBy::new(Order {
            nullable: T::NULLABLE,
            ..self.expr.order(direction)
        })
    }
}

impl<T, F> IntoExpr for Windowed<T, F> {
    fn into_expr(self) -> Expr {
        self.expr
    }
}

impl<T, F> From<Windowed<T, F>> for Selection {
    fn from(windowed: Windowed<T, F>) -> Self {
        windowed.expr.into()
    }
}

impl<T, F: Facts, S, I, K> Select<S, (I, K)> for Windowed<T, F>
where
    F::Tables: Within<S, I>,
    Fx<F::Tables, F::Bare, F::Agg>: AggOwn<S, K>,
{
    type Out = T;
    type Bare = F::Bare;
    type Agg = F::Agg;

    fn __push(self, columns: &mut Vec<Selection>) {
        columns.push(self.into());
    }
}
