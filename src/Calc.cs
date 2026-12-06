using System;
using System.Globalization;
using System.Text;

namespace BarDock;

/// <summary>
/// Sums typed into the search box: numbers, + − × ÷ ^ (and x for times), brackets, percent, sqrt(), pi and e.
/// A small hand-written parser: nothing typed is ever run as code.
/// </summary>
internal static class Calc
{
    /// <summary>
    /// The answer, when <paramref name="input"/> is a sum: it has a digit, at least one operator or function,
    /// and nothing that isn't maths. "2+2=" and "=2+2" work too.
    /// </summary>
    public static bool TryEvaluate(string input, out double result)
    {
        result = 0;
        string s = input.Trim();
        if (s.StartsWith('=')) s = s[1..];
        if (s.EndsWith('=')) s = s[..^1];
        if (s.Length == 0 || s.Length > 200) return false;
        bool digit = false;
        foreach (char c in s) if (char.IsAsciiDigit(c)) { digit = true; break; }
        if (!digit) return false;
        try
        {
            var p = new Parser(s);
            var (v, _) = p.Expression();
            p.SkipSpace();
            if (!p.AtEnd || !p.DidWork || double.IsNaN(v) || double.IsInfinity(v)) return false;
            result = Round(v);
            return true;
        }
        catch (FormatException) { return false; }
    }

    /// <summary>For showing: up to 10 significant digits, the user's own thousands separators, no trailing zeros.</summary>
    public static string Format(double v)
    {
        v = Round(v);
        double a = Math.Abs(v);
        if (a != 0 && (a >= 1e15 || a < 1e-9)) return v.ToString("G10", CultureInfo.CurrentCulture);
        return v.ToString("#,##0.##########", CultureInfo.CurrentCulture);
    }

    /// <summary>For the clipboard: the plain number, no separators ("1435.2").</summary>
    public static string Plain(double v)
    {
        v = Round(v);
        double a = Math.Abs(v);
        if (a != 0 && (a >= 1e15 || a < 1e-9)) return v.ToString("G10", CultureInfo.InvariantCulture);
        return v.ToString("0.##########", CultureInfo.InvariantCulture);
    }

    private static double Round(double v)
    {
        if (v == 0 || double.IsNaN(v) || double.IsInfinity(v)) return 0;
        double r = double.Parse(v.ToString("G10", CultureInfo.InvariantCulture), CultureInfo.InvariantCulture);
        return r == 0 ? 0 : r; // no "-0"
    }

    /// <summary>
    /// expression := term (('+' | '-') term)*
    /// term       := unary (('*' | '/') unary)*
    /// unary      := ('-' | '+') unary | power
    /// power      := postfix ('^' unary)?
    /// postfix    := primary '%'?
    /// primary    := number | '(' expression ')' | sqrt(…) | √x | pi | e
    /// </summary>
    private sealed class Parser
    {
        private readonly string _s;
        private int _i;
        private int _depth;

        /// <summary>True once something was actually worked out (an operator, a function, a percent).</summary>
        public bool DidWork { get; private set; }

        public Parser(string s) { _s = s; }

        public bool AtEnd => _i >= _s.Length;

        public void SkipSpace() { while (_i < _s.Length && char.IsWhiteSpace(_s[_i])) _i++; }

        private char Peek() { SkipSpace(); return _i < _s.Length ? _s[_i] : '\0'; }

        private static FormatException Bad() => new("not maths");

        /// <summary>The value, and whether it was a bare percentage (so "x + 15%" means x plus 15% of x).</summary>
        public (double v, bool pct) Expression()
        {
            if (++_depth > 64) throw Bad();
            var (v, pct) = Term();
            while (true)
            {
                char c = Peek();
                if (c is '+' or '-' or '−')
                {
                    _i++;
                    var (r, rp) = Term();
                    double add = rp ? v * r : r;
                    v = c == '+' ? v + add : v - add;
                    pct = false;
                    DidWork = true;
                }
                else break;
            }
            _depth--;
            return (v, pct);
        }

        private (double v, bool pct) Term()
        {
            var (v, pct) = Unary();
            while (true)
            {
                char c = Peek();
                if (c is '*' or '×' or '·' or 'x' or 'X' or '/' or '÷' or ':')
                {
                    _i++;
                    var (r, _) = Unary();
                    v = c is '/' or '÷' or ':' ? v / r : v * r;
                    pct = false;
                    DidWork = true;
                }
                else break;
            }
            return (v, pct);
        }

        private (double v, bool pct) Unary()
        {
            char c = Peek();
            if (c is '-' or '−') { _i++; var (v, p) = Unary(); return (-v, p); }
            if (c == '+') { _i++; return Unary(); }
            return Power();
        }

        private (double v, bool pct) Power()
        {
            var (v, pct) = Postfix();
            if (Peek() == '^')
            {
                _i++;
                var (r, _) = Unary(); // right to left: 2^3^2 = 2^9
                DidWork = true;
                return (Math.Pow(v, r), false);
            }
            return (v, pct);
        }

        private (double v, bool pct) Postfix()
        {
            double v = Primary();
            if (Peek() == '%')
            {
                _i++;
                DidWork = true;
                return (v / 100, true);
            }
            return (v, false);
        }

        private double Primary()
        {
            char c = Peek();
            if (c == '(')
            {
                _i++;
                var (v, _) = Expression();
                if (Peek() != ')') throw Bad();
                _i++;
                return v;
            }
            if (c == '√')
            {
                _i++;
                DidWork = true;
                return Math.Sqrt(Postfix().v);
            }
            if (char.IsAsciiDigit(c) || c == '.' || c == ',') return Number();
            if (c == 'π') { _i++; DidWork = true; return Math.PI; }
            if (char.IsAsciiLetter(c))
            {
                int start = _i;
                while (_i < _s.Length && char.IsAsciiLetter(_s[_i])) _i++;
                string word = _s[start.._i].ToLowerInvariant();
                switch (word)
                {
                    case "pi": DidWork = true; return Math.PI;
                    case "e": DidWork = true; return Math.E;
                    case "sqrt":
                        if (Peek() != '(') throw Bad();
                        _i++;
                        var (v, _) = Expression();
                        if (Peek() != ')') throw Bad();
                        _i++;
                        DidWork = true;
                        return Math.Sqrt(v);
                }
            }
            throw Bad();
        }

        /// <summary>
        /// A number, with "." or "," as the decimal mark. When both appear, the last one is the decimal mark
        /// and the other separates thousands ("1,234.5", "1.234,5"). A lone "," followed by exactly three digits
        /// separates thousands where the user's own language writes numbers that way ("1,500"); otherwise it is
        /// the decimal mark ("1,5").
        /// </summary>
        private double Number()
        {
            int start = _i;
            while (_i < _s.Length)
            {
                char ch = _s[_i];
                if (char.IsAsciiDigit(ch)) { _i++; continue; }
                // A separator only belongs to the number when a digit follows it ("2, 3" is not a number).
                if ((ch == '.' || ch == ',') && _i + 1 < _s.Length && char.IsAsciiDigit(_s[_i + 1])) { _i++; continue; }
                break;
            }
            string raw = _s[start.._i];
            if (raw.Length == 0) throw Bad();

            int dots = Count(raw, '.'), commas = Count(raw, ',');
            char? dec = null;
            if (dots > 0 && commas > 0)
            {
                dec = raw.LastIndexOf('.') > raw.LastIndexOf(',') ? '.' : ',';
                if (Count(raw, dec.Value) > 1) throw Bad();
            }
            else if (dots == 1) dec = '.';
            else if (commas == 1)
            {
                var nf = CultureInfo.CurrentCulture.NumberFormat;
                int after = raw.Length - raw.IndexOf(',') - 1;
                bool thousands = nf.NumberDecimalSeparator != "," && after == 3;
                dec = thousands ? null : ',';
            }
            // Several of the same mark ("1,234,567" or "1.234.567"): those separate thousands.

            var sb = new StringBuilder(raw.Length);
            foreach (char ch in raw)
            {
                if (char.IsAsciiDigit(ch)) sb.Append(ch);
                else if (ch == dec) sb.Append('.');
            }
            if (!double.TryParse(sb.ToString(), NumberStyles.AllowDecimalPoint, CultureInfo.InvariantCulture, out double v)) throw Bad();
            return v;
        }

        private static int Count(string s, char c)
        {
            int n = 0;
            foreach (char ch in s) if (ch == c) n++;
            return n;
        }
    }
}
