#!/bin/sh
printf '\033[1;32mgreen bold\033[0m \033[38;2;255;100;0mtruecolor\033[0m \033[7minverse\033[0m wide: 日本語 box: ┌─┐\n'
ls --color=always -la /home | head -5
echo; echo "reading stdin, type something:"; read x; echo "got: $x"; sleep 30
