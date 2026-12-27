@cli
Feature: Local command
  Scenario: Count the records
    Given an isolated Python interpreter
    When I collect records
    Then the command returns three records
