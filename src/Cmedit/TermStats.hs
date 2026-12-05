-- STUB (plan 0046): replaced by the leaf package at merge.
{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Placeholder for one terminal's command history and process statistics
-- (package STATS). Only what the hub uses in phase H1: the type and an
-- empty value for each terminal's slot. Overwritten when the real package
-- is merged.
module Cmedit.TermStats
  ( TermStats
  , emptyStats
  , statsBusy
  ) where

data TermStats = TermStats !Int
  deriving (Show)

emptyStats :: Int -> TermStats
emptyStats = TermStats

statsBusy :: TermStats -> Bool
statsBusy _ = False
