defmodule Counter do
  def bump(n) when is_integer(n), do: n + 1
  def keep(n), do: n
end
