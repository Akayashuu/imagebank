use strict;
use warnings;

my $token = qr~
    (?<!\w)b?r(\#*)".*?"\1
  | b?"(?:\\.|[^"\\])*"?
  | '\\(?:u\{[^}]*\}|.)'
  | '[^'\\]'
  | /\*.*?(?:\*/|\z)
~x;

my $found = 0;
while (my $line = <>) {
    chomp $line;
    next if $line =~ m{\A\s*///(?!/)} || $line =~ m{\A\s*//!};
    (my $code = $line) =~ s/$token/ /g;
    next unless $code =~ m{//};
    print "$ARGV:$.: $line\n";
    $found = 1;
} continue {
    close ARGV if eof;
}
exit($found ? 1 : 0);
